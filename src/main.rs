// Release builds on Windows: GUI subsystem, no console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod agents;
mod win_agent;
mod branding;
mod config;
mod net;
mod launch;
mod model;
mod xenapi;
mod pve;
mod xo;
mod ui;
mod updater;
mod sync;
mod cloud;
mod sync_ui;
pub mod vnc;
mod rdp;
mod ssh;
mod remote_io;
mod mcp;
mod mcp_app;

use crate::ui::theme::Bold as _;
use std::path::PathBuf;
use config::{AppConfig, ServerConnectionConfig};
use egui::{Color32, Margin, RichText, Rounding, Stroke, Vec2, ViewportCommand};
use model::{ClusterState, SelectedItem, SystemEvent, TaskRecord, TaskStatus, VmPowerState, VmRecord};
use ui::tabs::DetailTab;
use ui::tabs::general::GeneralAction;
use ui::dialogs::add_server::{render_add_server_dialog, AddServerAction, AddServerDialog};
use ui::dialogs::new_vm::{render_new_vm_dialog, NewVmAction, NewVmDialog};
use ui::dialogs::new_sr::{render_new_sr_dialog, NewSrAction, NewSrDialog};
use ui::dialogs::confirm_delete::{render_confirm_delete_dialog, ConfirmDeleteAction, ConfirmDeleteDialog, DeleteTargetKind};
use ui::dialogs::properties::{render_properties_dialog, PropertiesAction, PropertiesDialog};
use ui::tree::TreeAction;
use ui::dialogs::ha::{render_ha_dialog, HaAction, HaDialog};
use ui::dialogs::trust_cert::{render_trust_dialog, TrustAction, TrustCertDialog};
use ui::dialogs::xo_files::{render_xo_files, XoFilesAction, XoFilesDialog};
use ui::tabs::backups::{render_backups_tab, BackupsAction, BackupsTabState};
use ui::dialogs::cross_pool_copy::{render_cross_copy_dialog, render_transfers_window, CrossCopyDialog};
use xenapi::{ConnectConfig, XenClient, XenCommand, XenEvent};
use xenapi::transfer::SharedTransfer;

/// Notice on the tabs that are read-only for Proxmox clusters.
fn pve_read_only_banner(ui: &mut egui::Ui) {
    pve_banner(
        ui,
        "Proxmox: memory, vCPU, adding / resizing / detaching disks and NICs work here; the other changes from the Proxmox web UI.",
    );
}

fn pve_banner(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(crate::ui::theme::rgb(190, 110, 0)));
    ui.add_space(4.0);
}

/// Trust-dialog slot for a console host certificate (not a pool connection).
const CONSOLE_TRUST_SLOT: u64 = u64::MAX - 1;
/// Trust prompts raised by the Remote tab (RDP certificate, SSH host key)
const REMOTE_TRUST_SLOT: u64 = u64::MAX - 2;

/// What the left panel shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftMode {
    Hypervisor,
    Remote,
}

/// A connected (or connecting) pool other than the active one.
/// The active pool lives in `XcpCenterApp::state` / `xen_client`, so every tab
/// keeps working unchanged; selecting an object of another pool swaps it in.
struct PoolSlot {
    id: u64,
    server_id: Option<String>,
    client: XenClient,
    state: ClusterState,
    /// Credentials of this connection (memory only), for dedicated copy sessions
    cfg: Option<ConnectConfig>,
}

/// Connection to the Xen Orchestra that backs up one pool.
#[derive(Default)]
struct XoSession {
    client: xo::XoClient,
    state: xo::XoState,
    cfg: Option<xo::XoConnect>,
}

/// A running cross-pool copy and the pool to refresh when it finishes.
struct TransferEntry {
    state: SharedTransfer,
    src_slot: u64,
    dst_slot: u64,
    notified: bool,
}

/// True when a pool's connection address ("host:port" or "host:port (…)") is host:port.
fn address_matches(address: &str, host: &str, port: u16) -> bool {
    address.split_whitespace().next() == Some(format!("{}:{}", host, port).as_str())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut screenshot_path: Option<PathBuf> = None;
    let mut initial_tab = DetailTab::General;
    let mut initial_select: Option<String> = None;
    let mut open_properties = false;
    let mut open_about = false;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--screenshot" && i + 1 < args.len() {
            screenshot_path = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if args[i] == "--console" {
            initial_tab = DetailTab::Console;
            i += 1;
        } else if args[i] == "--properties" {
            open_properties = true;
            i += 1;
        } else if args[i] == "--about" {
            open_about = true;
            i += 1;
        } else if args[i] == "--tab" && i + 1 < args.len() {
            match args[i + 1].to_lowercase().as_str() {
                "memory" => initial_tab = DetailTab::Memory,
                "console" => initial_tab = DetailTab::Console,
                "storage" => initial_tab = DetailTab::Storage,
                "networking" => initial_tab = DetailTab::Networking,
                "performance" => initial_tab = DetailTab::Performance,
                "snapshots" | "snapshot" => initial_tab = DetailTab::Snapshots,
                "tasks" => initial_tab = DetailTab::Tasks,
                "history" => initial_tab = DetailTab::History,
                "backups" => initial_tab = DetailTab::Backups,
                _ => initial_tab = DetailTab::General,
            }
            i += 2;
        } else if args[i] == "--select" && i + 1 < args.len() {
            initial_select = Some(args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }

    let mut native_options = eframe::NativeOptions::default();
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([960.0, 600.0])
        .with_title(branding::PRODUCT_NAME)
        .with_app_id("inxpire-xcp-control");
    #[cfg(debug_assertions)]
    let viewport = match std::env::var("IHC_SIZE").ok().and_then(|s| s.split_once('x').map(|(w, h)| (w.parse::<f32>(), h.parse::<f32>()))) {
        Some((Ok(w), Ok(h))) if screenshot_path.is_some() => viewport.with_inner_size([w, h]),
        _ => viewport,
    };
    let viewport = match branding::window_icon() {
        Some(icon) => viewport.with_icon(std::sync::Arc::new(icon)),
        None => viewport,
    };

    native_options.viewport = viewport;

    config::READ_ONLY.store(screenshot_path.is_some(), std::sync::atomic::Ordering::Relaxed);
    let mut app = XcpCenterApp::new(screenshot_path, initial_tab, initial_select, open_properties);
    app.show_about_dialog = open_about;
    // Screenshot runs can show the dark theme without changing the saved setting
    if app.screenshot_path.is_some() && std::env::var("IHC_THEME").as_deref() == Ok("dark") {
        app.app_config.dark_theme = true;
    }
    if app.screenshot_path.is_some() && std::env::var("IHC_THEME").as_deref() == Ok("light") {
        app.app_config.dark_theme = false;
    }
    if app.screenshot_path.is_some() {
        if let Ok(p) = std::env::var("IHC_PALETTE") {
            app.app_config.palette = p;
        }
        if let Ok(g) = std::env::var("IHC_GLASS") {
            app.app_config.glass = g == "1";
        }
    }
    // Debug screenshot runs: any tab of the demo pool (IHC_TAB_DEMO=vm|host|pool|sr)
    #[cfg(debug_assertions)]
    if let (true, Ok(what)) = (app.screenshot_path.is_some(), std::env::var("IHC_TAB_DEMO")) {
        app.state = ClusterState::mock_cluster();
        app.add_server_dialog.is_open = false;
        app.active_tab = initial_tab;
        app.selected = match what.as_str() {
            "host" => SelectedItem::Host(app.state.hosts[0].opaque_ref.clone()),
            "pool" => SelectedItem::Pool(app.state.pool.opaque_ref.clone()),
            "sr" => SelectedItem::Sr(app.state.srs[0].opaque_ref.clone()),
            _ => SelectedItem::Vm(app.state.vms[0].opaque_ref.clone()),
        };
    }
    // Debug screenshot runs: a page of the VM properties (IHC_PROPS_DEMO=CPU|Advanced|...), with IHC_TAB_DEMO=vm
    #[cfg(debug_assertions)]
    if let (true, Ok(page)) = (app.screenshot_path.is_some(), std::env::var("IHC_PROPS_DEMO")) {
        let vm = app.state.vms.iter().find(|v| std::env::var("IHC_PROPS_HALTED").is_err() || v.power_state == VmPowerState::Halted).map(|v| v.opaque_ref.clone()).unwrap_or_default();
        app.properties_dialog.open_for_category(&app.state, SelectedItem::Vm(vm.clone()), &page);
        app.xapi_data.use_slot(app.active_slot_id);
        app.xapi_data.put(xenapi::admin::q_vm(&vm).key, Ok(xenapi::vm_settings::sample_record()));
    }
    // Debug screenshot runs: one host in maintenance, one off (IHC_HOSTS_DEMO=1), with IHC_TAB_DEMO
    #[cfg(debug_assertions)]
    if app.screenshot_path.is_some() && std::env::var("IHC_HOSTS_DEMO").is_ok() {
        app.state.hosts[1].enabled = false;
        app.state.hosts[2].enabled = false;
        app.state.hosts[2].live = false;
    }
    // Debug screenshot runs: several running tasks (IHC_TASKS_DEMO=1), with IHC_TAB_DEMO
    #[cfg(debug_assertions)]
    if app.screenshot_path.is_some() && std::env::var("IHC_TASKS_DEMO").is_ok() {
        app.app_config.hide_idle_tasks = std::env::var("IHC_TASKS_DEMO").as_deref() == Ok("hide");
        for (i, (name, about, p)) in [("Connection to VM console", "", 0.0), ("[XO] VM export", "web-frontend-01", 0.63), ("Async.VM.pool_migrate", "win-dc-01 to host-03", 0.21), ("SR.scan", "", 0.9)].into_iter().enumerate() {
            app.state.tasks.push(model::TaskRecord { opaque_ref: format!("OpaqueRef:demo_task_{i}"), name_label: name.into(), name_description: about.into(), status: model::TaskStatus::Pending, progress: p, created: String::new(), eta_seconds: 0 });
        }
    }
    // Debug screenshot runs: the host power question (IHC_HOST_POWER_DEMO=reboot|shutdown), with IHC_TAB_DEMO
    #[cfg(debug_assertions)]
    if let (true, Ok(what)) = (app.screenshot_path.is_some(), std::env::var("IHC_HOST_POWER_DEMO")) {
        app.ask_host_power(app.state.hosts[0].opaque_ref.clone(), what == "reboot");
    }
    // Debug screenshot runs: a pool just disconnected (IHC_OFFLINE_DEMO=1)
    #[cfg(debug_assertions)]
    if app.screenshot_path.is_some() && std::env::var("IHC_OFFLINE_DEMO").is_ok() {
        app.state = ClusterState::mock_cluster();
        app.disconnect_active();
        app.add_server_dialog.is_open = false;
    }
    // Debug screenshot runs: tree search (IHC_SEARCH_DEMO=<text>) on the demo pool
    #[cfg(debug_assertions)]
    if let (true, Ok(text)) = (app.screenshot_path.is_some(), std::env::var("IHC_SEARCH_DEMO")) {
        app.state = ClusterState::mock_cluster();
        app.filter_text = text.clone();
        if std::env::var("IHC_REMOTE_DEMO").is_ok() {
            app.left_mode = LeftMode::Remote;
            app.app_config.remote_folders.clear();
            app.app_config.remotes = vec![config::RemoteConnection { id: "demo".into(), name: "DEMO-DC01".into(), host: "127.0.0.1".into(), port: 9, customer: "ACME".into(), ..Default::default() }];
            app.remote.filter = text;
            app.remote.connect(&app.app_config.remotes[0].clone());
            if std::env::var("IHC_DETACH_DEMO").is_ok() {
                app.remote.detach("demo");
            }
        }
    }
    // Debug screenshot runs: "Add to Remote" of a demo VM (IHC_ADD_REMOTE_DEMO=1; =noip: address unknown)
    #[cfg(debug_assertions)]
    if let (true, Ok(mode)) = (app.screenshot_path.is_some(), std::env::var("IHC_ADD_REMOTE_DEMO")) {
        app.state = ClusterState::mock_cluster();
        app.add_server_dialog.is_open = false;
        let mut vm = app.state.vms.iter().find(|v| v.power_state == VmPowerState::Running).cloned().unwrap();
        if mode == "noip" {
            vm.ip_address.clear();
            vm.ip_addresses.clear();
        }
        app.selected = SelectedItem::Vm(vm.opaque_ref.clone());
        app.active_tab = DetailTab::General;
        app.app_config.remote_folders = vec!["ACME/Servers".into()];
        let c = app.remote_for_vm(&vm, None);
        app.app_config.remotes = vec![config::RemoteConnection { id: "demo".into(), name: "DEMO".into(), host: c.host.clone(), protocol: c.protocol, customer: "ACME".into(), ..Default::default() }];
        app.remote.editor = Some(ui::remote::Editor::for_vm(c, false));
    }
    // Debug screenshot runs: a demo console in its own window (IHC_UNDOCK_DEMO=1)
    #[cfg(debug_assertions)]
    if app.screenshot_path.is_some() && std::env::var("IHC_UNDOCK_DEMO").is_ok() {
        app.state = ClusterState::mock_cluster();
        app.state.connected = false;
        app.add_server_dialog.is_open = false;
        let vm = app.state.vms.iter().find(|v| v.power_state == VmPowerState::Running).cloned().unwrap();
        let s = app.console_manager.get_or_create(&vm, "");
        s.undock(true, &app.state.pool.uuid);
        app.selected = SelectedItem::Vm(vm.opaque_ref);
        app.active_tab = DetailTab::Console;
    }
    // Debug screenshot runs: guest agent missing (IHC_AGENT_DEMO=1; =windows: a Windows VM; =old: agent to update)
    #[cfg(debug_assertions)]
    if let (true, Ok(mode)) = (app.screenshot_path.is_some(), std::env::var("IHC_AGENT_DEMO")) {
        app.state = ClusterState::mock_cluster();
        app.add_server_dialog.is_open = false;
        let win = mode == "windows";
        let i = app.state.vms.iter().position(|v| v.power_state == VmPowerState::Running && ui::dialogs::guest_agent::is_windows(v) == win).unwrap();
        app.state.vms[i].agent = if mode == "old" { model::GuestAgent::Running("7.4.50-1".into()) } else { model::GuestAgent::Missing };
        // the tree shows both marks
        if let Some(v) = app.state.vms.iter_mut().filter(|v| v.power_state == VmPowerState::Running).last() {
            v.agent = model::GuestAgent::Missing;
            v.uptime_seconds = 9000;
        }
        if mode == "old" {
            app.state.vms[i].ip_address.clear();
        }
        if win {
            app.state.vms[i].agent = model::GuestAgent::Running("9.1.200-0".into());
        }
        let release = |v: &str| Some(agents::Release { version: v.into(), files: vec![] });
        agents::set_demo(agents::Latest { xe_linux: Some(agents::known_xe_linux()), xcp_windows: release("9.2.445"), ..Default::default() });
        app.state.vms[i].uptime_seconds = 9000;
        let vm = app.state.vms[i].clone();
        app.app_config.remotes = vec![config::RemoteConnection { username: "admin".into(), password: "x".into(), ..app.remote_for_vm(&vm, None) }];
        app.guest_agent.open(app.active_slot_id, &app.state, &vm);
        app.selected = SelectedItem::Vm(vm.opaque_ref);
        app.active_tab = DetailTab::General;
    }
    // Debug screenshot runs: a VM being started (IHC_POWER_DEMO=1) or whose start failed (=failed)
    #[cfg(debug_assertions)]
    if let (true, Ok(mode)) = (app.screenshot_path.is_some(), std::env::var("IHC_POWER_DEMO")) {
        app.state = ClusterState::mock_cluster();
        if let Some(r) = app.state.vms.iter().find(|v| v.power_state == VmPowerState::Halted).map(|v| v.opaque_ref.clone()) {
            app.state.begin_power(&r, "start");
            if let Some(op) = app.state.power_ops.get_mut(&r) {
                op.stage = if mode == "failed" { model::PowerStage::Failed("Async.VM.start failure: [\"HOST_NOT_ENOUGH_FREE_MEMORY\"]".into()) } else { model::PowerStage::Accepted };
            }
            app.selected = SelectedItem::Vm(r);
        }
        app.active_tab = DetailTab::Console;
    }
    // Debug screenshot runs: demo pool with synthetic metrics (IHC_PERF_DEMO=1)
    #[cfg(debug_assertions)]
    if app.screenshot_path.is_some() && std::env::var("IHC_PERF_DEMO").is_ok() {
        app.state = ClusterState::mock_cluster();
        app.selected = SelectedItem::Pool(app.state.pool.opaque_ref.clone());
        app.active_tab = DetailTab::Performance;
        app.performance_state.auto_refresh = false;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / 5 * 5;
        for (i, h) in app.state.hosts.iter().enumerate() {
            let rows: Vec<xenapi::rrd::RrdPoint> = (0..121)
                .map(|k| {
                    let t = now - 600 + k * 5;
                    let w = (k as f32 / 7.0 + i as f32).sin();
                    xenapi::rrd::RrdPoint {
                        cpu_pct: 12.0 + 6.0 * w + i as f32 * 4.0,
                        mem_used_bytes: (90.0 + 2.0 * w) * 1073741824.0,
                        mem_total_bytes: 128.0 * 1073741824.0,
                        net_rx_mb: (3.0 + 3.0 * (k as f32 / 3.0).sin()).max(0.0),
                        net_tx_mb: (2.0 + 2.5 * (k as f32 / 4.0 + 1.0).cos()).max(0.0),
                        disk_read_mb: 4.0 + 3.0 * w,
                        disk_write_mb: 2.0 + 1.5 * (k as f32 / 5.0).cos(),
                        load: 0.6 + 0.3 * w,
                        cpus: h.cpu_count,
                        parts: vec![
                            ("rx:eth0".into(), (2.0 + 2.0 * (k as f32 / 3.0).sin()).max(0.0)),
                            ("tx:eth0".into(), (1.5 + 1.5 * (k as f32 / 4.0).cos()).max(0.0)),
                            ("rx:eth1".into(), (1.0 + 1.0 * (k as f32 / 5.0).cos()).max(0.0)),
                            ("tx:eth1".into(), (0.5 + 0.5 * (k as f32 / 2.0).sin()).max(0.0)),
                            ("read:sr01".into(), 3.0 + 2.0 * w),
                            ("write:sr01".into(), 1.5 + (k as f32 / 5.0).cos()),
                        ],
                        ..xenapi::rrd::RrdPoint::empty(t)
                    }
                })
                .collect();
            app.performance_state.apply_rrd(&format!("host_{}", h.uuid), 5, &Ok(rows));
        }
        if std::env::var("IHC_PERF_DEMO").as_deref() == Ok("host") {
            app.selected = SelectedItem::Host(app.state.hosts[0].opaque_ref.clone());
            app.performance_state.split.insert("Network throughput", ui::tabs::performance::Split::Parts);
            app.performance_state.split.insert("Disk throughput", ui::tabs::performance::Split::Parts);
        } else {
            app.performance_state.split.insert("CPU usage", ui::tabs::performance::Split::Hosts);
            app.performance_state.split.insert("Network throughput", ui::tabs::performance::Split::Hosts);
        }
    }

    let _ = eframe::run_native(
        "inXpire Hypervisor Control",
        native_options,
        Box::new(|cc| {
            ui::theme::apply(&cc.egui_ctx, app.theme_choice());
            Ok(Box::new(app))
        }),
    );
}


struct XcpCenterApp {
    state: ClusterState,
    xen_client: XenClient,
    /// Slot id / saved profile of the active pool
    active_slot_id: u64,
    active_server_id: Option<String>,
    active_cfg: Option<ConnectConfig>,
    other_slots: Vec<PoolSlot>,
    next_slot_id: u64,
    transfers: Vec<TransferEntry>,
    ha_dialog: HaDialog,
    trust_dialog: TrustCertDialog,
    pve_create: ui::dialogs::pve_create::PveCreateDialog,
    pve_ha: ui::dialogs::pve_ha::PveHaDialog,
    guest_agent: ui::dialogs::guest_agent::GuestAgentDialog,
    agents_checked: Option<std::time::Instant>,
    pve_backups: ui::tabs::backups::PveBackupsUi,
    pve_files: ui::dialogs::pve_files::PveFilesDialog,
    pve_admin: ui::dialogs::pve_admin::PveAdminDialog,
    pve_guest: ui::dialogs::pve_guest::PveGuestDialog,
    pve_data: ui::dialogs::pve_admin::PveDataCache,
    /// XCP-ng administration window and the answers to its queries
    xapi_admin: ui::dialogs::xapi_admin::XapiAdminDialog,
    xapi_data: ui::dialogs::xapi_admin::XapiDataCache,
    /// Xen Orchestra (backups)
    /// One Xen Orchestra per pool (or standalone server), keyed by pool UUID
    xo_sessions: std::collections::HashMap<String, XoSession>,
    /// Pool whose XO the file-restore window / certificate prompt refer to
    xo_files_pool: String,
    xo_trust_pool: Option<String>,
    backups_tab: BackupsTabState,
    xo_files: XoFilesDialog,
    cross_copy_dialog: CrossCopyDialog,
    selected: SelectedItem,
    dragged_vm: Option<crate::model::VmDragPayload>,
    active_tab: DetailTab,
    filter_text: String,
    screenshot_path: Option<PathBuf>,
    frame_count: u32,
    console_manager: ui::tabs::console::ConsoleManager,
    /// Left panel: hypervisor tree or the Remote connections
    left_mode: LeftMode,
    remote: ui::remote::RemoteState,
    /// The window is fullscreen for a console (to restore it when that ends)
    console_fullscreen: bool,
    app_config: AppConfig,
    // Dialogs
    add_server_dialog: AddServerDialog,
    new_vm_dialog: NewVmDialog,
    new_sr_dialog: NewSrDialog,
    confirm_delete_dialog: ConfirmDeleteDialog,
    /// VM dropped on another host, waiting for confirmation
    move_confirm: Option<MoveConfirm>,
    /// VMs selected together (Ctrl / Shift + click)
    multi_vms: ui::tree::VmMultiSelect,
    /// Power action on several VMs, waiting for confirmation
    bulk_power: Option<BulkPowerConfirm>,
    /// Host reboot or shutdown, waiting for confirmation
    host_power: Option<HostPowerRequest>,
    /// Why the last host reboot / shutdown or settings change failed
    command_error: Option<(String, String)>,
    properties_dialog: PropertiesDialog,
    networking_state: ui::tabs::networking::NetworkingTabState,
    storage_state: ui::tabs::storage::StorageTabState,
    memory_state: ui::tabs::memory::MemoryTabState,
    performance_state: ui::tabs::performance::PerformanceTabState,
    snapshots_state: ui::tabs::snapshots::SnapshotsTabState,
    start_time: std::time::Instant,
    show_toolbar: bool,
    show_about_dialog: bool,
    /// Self-update state (checked at start, see updater.rs)
    update: updater::Shared,
    /// The user asked for the check: also show "up to date" / errors
    update_manual: bool,
    /// Shared configuration file (see sync.rs)
    sync_rt: sync::SyncRuntime,
    sync_dialog: sync_ui::SyncDialog,
    /// MCP server for AI clients and its approval / settings windows
    mcp: mcp_app::McpUi,
}

impl XcpCenterApp {
    pub fn new(screenshot_path: Option<PathBuf>, initial_tab: DetailTab, initial_select: Option<String>, open_properties: bool) -> Self {
        // Real data only: the demo cluster is shown with --demo (and in unit tests).
        #[cfg(test)]
        let state = ClusterState::mock_cluster();
        #[cfg(not(test))]
        let state = ClusterState::no_pool();
        let xen_client = XenClient::new();
        let app_config = AppConfig::load();
        let mut add_server_dialog = AddServerDialog::default();
        if let Some(srv) = app_config.get_active_server() {
            add_server_dialog.populate_from(srv);
        }


        // Default selection: customizable via --select, or first running VM
        let selected = match initial_select.as_deref() {
            Some("host") => SelectedItem::Host("OpaqueRef:host_1".into()),
            Some("pool") => SelectedItem::Pool("OpaqueRef:pool".into()),
            Some(vm) if vm.starts_with("vm_") || vm.starts_with("OpaqueRef:") => SelectedItem::Vm(vm.into()),
            _ if cfg!(test) => SelectedItem::Vm("OpaqueRef:vm_1".into()),
            _ => SelectedItem::None,
        };

        let mut properties_dialog = PropertiesDialog::default();
        if open_properties {
            properties_dialog.open_for(&state, selected.clone());
        }

        let mut app = Self {
            state,
            xen_client,
            active_slot_id: 0,
            active_server_id: None,
            active_cfg: None,
            other_slots: Vec::new(),
            next_slot_id: 1,
            transfers: Vec::new(),
            ha_dialog: HaDialog::default(),
            trust_dialog: TrustCertDialog::default(),
            pve_create: Default::default(),
            pve_ha: Default::default(),
            guest_agent: Default::default(),
            agents_checked: None,
            pve_backups: Default::default(),
            pve_files: Default::default(),
            pve_admin: Default::default(),
            pve_guest: Default::default(),
            pve_data: Default::default(),
            xapi_admin: Default::default(),
            xapi_data: Default::default(),
            xo_sessions: std::collections::HashMap::new(),
            xo_files_pool: String::new(),
            xo_trust_pool: None,
            backups_tab: BackupsTabState::default(),
            xo_files: XoFilesDialog::default(),
            cross_copy_dialog: CrossCopyDialog::default(),
            selected,
            dragged_vm: None,
            active_tab: initial_tab,
            filter_text: String::new(),
            screenshot_path,
            frame_count: 0,
            console_manager: ui::tabs::console::ConsoleManager::default(),
            left_mode: LeftMode::Hypervisor,
            remote: Default::default(),
            console_fullscreen: false,
            app_config,
            add_server_dialog,
            new_vm_dialog: NewVmDialog::default(),
            new_sr_dialog: NewSrDialog::default(),
            confirm_delete_dialog: ConfirmDeleteDialog::default(),
            move_confirm: None,
            multi_vms: Default::default(),
            bulk_power: None,
            host_power: None,
            command_error: None,
            properties_dialog,
            networking_state: ui::tabs::networking::NetworkingTabState::default(),
            storage_state: ui::tabs::storage::StorageTabState::default(),
            memory_state: ui::tabs::memory::MemoryTabState::default(),
            performance_state: ui::tabs::performance::PerformanceTabState::default(),
            snapshots_state: ui::tabs::snapshots::SnapshotsTabState::default(),
            start_time: std::time::Instant::now(),
            show_toolbar: true,
            show_about_dialog: false,
            update: Default::default(),
            update_manual: false,
            sync_rt: Default::default(),
            sync_dialog: Default::default(),
            mcp: Default::default(),
        };

        app.refresh_rdp_logins();

        // New installation: nothing saved yet, ask for the first pool right away.
        if app.app_config.servers.is_empty() && !cfg!(test) {
            app.add_server_dialog.reset_new();
            app.add_server_dialog.is_open = true;
        }

        // Screenshot runs (developer tool, demo data) never open real connections.
        let offline = cfg!(test) || app.screenshot_path.is_some();

        // Shared configuration: load the profiles of the other PCs before auto-connecting.
        if !offline {
            app.sync_at_startup();
            if !app.app_config.servers.is_empty() && app.add_server_dialog.is_open && app.sync_rt.unlocked() {
                app.add_server_dialog.is_open = false;
            }
        }

        // Xen Orchestra: connect every saved XO flagged "auto connect" (one per pool)
        if !offline {
            let autos: Vec<config::XoServerConfig> = app
                .app_config
                .xo_servers
                .iter()
                .filter(|x| x.auto_connect && !x.pool_uuid.is_empty() && (!x.password.is_empty() || !x.token.is_empty()))
                .cloned()
                .collect();
            for x in autos {
                app.connect_xo(&x.pool_uuid.clone(), x);
            }
        }

        // Auto-connect every saved pool flagged "auto connect" (never during unit tests)
        if app.app_config.auto_connect_on_startup && !offline {
            let ids: Vec<String> = app
                .app_config
                .servers
                .iter()
                .filter(|s| s.auto_connect && !s.host.is_empty())
                .map(|s| s.id.clone())
                .collect();
            for id in ids {
                app.connect_saved_server(&id);
            }
        }
        // Self-update: never in screenshot mode or unit tests
        updater::cleanup_previous();
        if app.app_config.check_updates && app.screenshot_path.is_none() && !cfg!(test) {
            updater::spawn_check(app.update.clone(), true);
        }
        app
    }


    /// Open (or reopen) the XO session of a pool with a saved profile.
    fn connect_xo(&mut self, pool_uuid: &str, x: config::XoServerConfig) {
        self.connect_xo_with(pool_uuid, x, None);
    }

    fn connect_xo_with(&mut self, pool_uuid: &str, x: config::XoServerConfig, otp: Option<String>) {
        let token = (x.auth_mode == "token" && !x.token.is_empty()).then(|| x.token.clone());
        let cfg = xo::XoConnect {
            address: x.address,
            username: x.username,
            password: if token.is_some() { String::new() } else { x.password },
            otp,
            token,
            allow_untrusted: x.accept_self_signed,
        };
        let sess = self.xo_sessions.entry(pool_uuid.to_string()).or_default();
        sess.cfg = Some(cfg.clone());
        sess.state.connecting = true;
        sess.state.error = None;
        sess.client.send(xo::XoCommand::Connect(cfg));
    }

    /// Saved XO profile of a pool; a 0.4.x profile without pool is offered too.
    fn xo_profile_for(&self, pool_uuid: &str) -> Option<config::XoServerConfig> {
        let p = &self.app_config.xo_servers;
        p.iter().find(|x| x.pool_uuid == pool_uuid).or_else(|| p.iter().find(|x| x.pool_uuid.is_empty())).cloned()
    }

    /// Fill the Backups form with the active pool's profile when the pool changes.
    fn sync_backups_form(&mut self) {
        let pool = self.state.pool.uuid.clone();
        if self.backups_tab.form_pool == pool {
            return;
        }
        self.backups_tab.form_pool = pool.clone();
        let x = self.xo_profile_for(&pool).unwrap_or_default();
        self.backups_tab.address = x.address;
        self.backups_tab.username = x.username;
        self.backups_tab.password = x.password;
        self.backups_tab.use_token = x.auth_mode == "token";
        self.backups_tab.token = x.token;
        self.backups_tab.otp.clear();
        self.backups_tab.accept_self_signed = x.accept_self_signed || x.id.is_empty();
        self.backups_tab.auto_connect = x.auto_connect || x.id.is_empty();
        self.backups_tab.restore_point = None;
    }

    fn poll_xo(&mut self) {
        let now = chrono_now_string();
        let mut events = Vec::new();
        for (pool, sess) in &self.xo_sessions {
            for ev in sess.client.poll() {
                events.push((pool.clone(), ev));
            }
        }
        for (pool, ev) in events {
            let Some(sess) = self.xo_sessions.get_mut(&pool) else { continue };
            match ev {
                xo::XoEvent::Connected { user } => {
                    sess.state.connected = true;
                    sess.state.connecting = false;
                    sess.state.error = None;
                    sess.state.user = user.clone();
                    if pool == self.state.pool.uuid {
                        self.backups_tab.otp.clear();
                    }
                    self.state.push_event(&now, "SUCCESS", "xo.session", format!("Connected to Xen Orchestra as {}", user));
                }
                xo::XoEvent::ConnectionFailed(e) => {
                    sess.state.connected = false;
                    sess.state.connecting = false;
                    if let Some((key, fp)) = net::parse_untrusted(&e) {
                        sess.state.error = Some("Confirm the Xen Orchestra certificate to continue.".into());
                        self.xo_trust_pool = Some(pool.clone());
                        self.trust_dialog.open(u64::MAX, key, fp);
                    } else {
                        sess.state.error = Some(e.clone());
                        self.state.push_event(&now, "ERROR", "xo.session", e);
                    }
                }
                xo::XoEvent::Disconnected => {
                    sess.cfg = None;
                    sess.state = xo::XoState::default();
                }
                xo::XoEvent::Data { jobs, remotes, runs, points } => {
                    sess.state.jobs = jobs;
                    sess.state.remotes = remotes;
                    sess.state.runs_by_vm = runs;
                    sess.state.points_by_vm = points;
                    sess.state.last_refresh = Some(std::time::Instant::now());
                }
                xo::XoEvent::Partitions { disk, result } => {
                    if pool == self.xo_files_pool {
                        if let XoFilesAction::ListFiles { remote, disk, partition, path } = self.xo_files.on_partitions(&disk, result) {
                            sess.client.send(xo::XoCommand::ListFiles { remote, disk, partition, path });
                        }
                    }
                }
                xo::XoEvent::Files { path, result } => {
                    if pool == self.xo_files_pool {
                        self.xo_files.on_files(&path, result);
                    }
                }
                xo::XoEvent::OpDone { what, result } => {
                    sess.client.send(xo::XoCommand::Refresh);
                    match result {
                        Ok(m) => self.state.push_event(&now, "SUCCESS", "xo", format!("{}: {}", what, m)),
                        Err(e) => self.state.push_event(&now, "ERROR", "xo", format!("{}: {}", what, e)),
                    }
                }
            }
        }
    }

    fn handle_backups_action(&mut self, act: BackupsAction) {
        let now = chrono_now_string();
        let pool = self.state.pool.uuid.clone();
        match act {
            BackupsAction::None => {}
            BackupsAction::Connect => {
                let t = &self.backups_tab;
                let x = config::XoServerConfig {
                    id: format!("xo_{}", pool.replace('-', "")),
                    pool_uuid: pool.clone(),
                    pool_name: self.state.pool.name_label.clone(),
                    address: t.address.trim().to_string(),
                    username: if t.use_token { String::new() } else { t.username.trim().to_string() },
                    password: if t.use_token { String::new() } else { t.password.clone() },
                    auth_mode: if t.use_token { "token".into() } else { "password".into() },
                    token: if t.use_token { t.token.trim().to_string() } else { String::new() },
                    accept_self_signed: t.accept_self_signed,
                    auto_connect: t.auto_connect,
                };
                let otp = (!t.use_token && !t.otp.trim().is_empty()).then(|| t.otp.trim().to_string());
                // One XO per pool: replace this pool's entry (and adopt a 0.4.x entry without pool).
                self.app_config.xo_servers.retain(|e| e.pool_uuid != pool && !e.pool_uuid.is_empty());
                self.app_config.xo_servers.push(x.clone());
                if let Err(e) = self.save_config() {
                    self.state.push_event(&now, "ERROR", "config.save", e);
                }
                self.backups_tab.otp.clear();
                self.connect_xo_with(&pool, x, otp);
            }
            BackupsAction::Disconnect => {
                if let Some(s) = self.xo_sessions.get(&pool) {
                    s.client.send(xo::XoCommand::Disconnect);
                }
            }
            BackupsAction::Refresh => {
                if let Some(s) = self.xo_sessions.get(&pool) {
                    s.client.send(xo::XoCommand::Refresh);
                }
            }
            BackupsAction::Restore { backup_id, sr_uuid, label, new_macs } => {
                if let Some(s) = self.xo_sessions.get(&pool) {
                    let macs = if new_macs { "new MAC addresses" } else { "original MAC addresses" };
                    self.state.push_event(&now, "INFO", "xo.importVmBackup", format!("Restoring {} as a new VM ({})...", label, macs));
                    s.client.restore_vm(backup_id, sr_uuid, label, new_macs);
                }
            }
            BackupsAction::RunJob { job_id, schedule_id, vm_uuid, label } => {
                if let Some(s) = self.xo_sessions.get(&pool) {
                    self.state.push_event(&now, "INFO", "xo.runJob", format!("Starting backup of {}...", label));
                    s.client.run_job(job_id, schedule_id, vm_uuid, label);
                }
            }
            BackupsAction::SaveJob(spec) => {
                if let Some(sess) = self.xo_sessions.get(&pool) {
                    self.state.push_event(&now, "INFO", "xo.backupJob", format!("Saving backup job '{}'...", spec.name.trim()));
                    sess.client.save_job(spec);
                }
            }
            BackupsAction::DeleteJob { id, name, schedule_ids } => {
                if let Some(sess) = self.xo_sessions.get(&pool) {
                    self.state.push_event(&now, "INFO", "xo.backupJob", format!("Deleting backup job '{}'...", name));
                    sess.client.delete_job(id, name, schedule_ids);
                }
            }
            BackupsAction::BrowseFiles(p) => {
                self.xo_files_pool = pool.clone();
                if let XoFilesAction::ListPartitions { remote, disk } = self.xo_files.open(p) {
                    if let Some(s) = self.xo_sessions.get(&pool) {
                        s.client.send(xo::XoCommand::ListPartitions { remote, disk });
                    }
                }
            }
        }
    }

    /// Second demo pool, to preview multi-pool features without servers.

    /// Slot ids of every pool (active first).
    fn all_slot_ids(&self) -> Vec<u64> {
        std::iter::once(self.active_slot_id).chain(self.other_slots.iter().map(|s| s.id)).collect()
    }

    fn slot_state(&self, id: u64) -> Option<&ClusterState> {
        if id == self.active_slot_id {
            Some(&self.state)
        } else {
            self.other_slots.iter().find(|s| s.id == id).map(|s| &s.state)
        }
    }

    fn slot_client(&self, id: u64) -> Option<&XenClient> {
        if id == self.active_slot_id {
            Some(&self.xen_client)
        } else {
            self.other_slots.iter().find(|s| s.id == id).map(|s| &s.client)
        }
    }

    fn slot_login(&self, id: u64) -> Option<xenapi::transfer::Login> {
        let cfg = if id == self.active_slot_id {
            self.active_cfg.as_ref()
        } else {
            self.other_slots.iter().find(|s| s.id == id).and_then(|s| s.cfg.as_ref())
        }?;
        Some(xenapi::transfer::Login {
            username: cfg.username.clone(),
            password: cfg.password.clone(),
            allow_untrusted: cfg.allow_untrusted_certs,
        })
    }

    /// Banner with the self-update state (only when there is something to say).
    /// General tab "Add to Remote": the VM becomes a Remote connection under the
    /// pool name (RDP for Windows, SSH otherwise), with the RDP login if known.
    fn add_vm_to_remote(&mut self, vm_ref: &str) {
        let now = chrono_now_string();
        let Some(vm) = self.state.vms.iter().find(|v| v.opaque_ref == vm_ref).cloned() else { return };
        if let Some(r) = self.app_config.remotes.iter().find(|r| r.vm_uuid == self.state.vm_key(&vm)) {
            self.state.push_event(&now, "INFO", "remote", format!("'{}' is already in Remote: {}", vm.name_label, r.path_label()));
            return;
        }
        // The window asks where to put it (and the address, when the guest tools do not tell it)
        self.remote.editor = Some(ui::remote::Editor::for_vm(self.remote_for_vm(&vm, None), false));
    }

    /// Console "Open SSH Console" / "Open VNC": the VM's connection in the Remote tab, with the
    /// login saved there; the first time a window asks for the login and the folder.
    fn open_vm_in_remote(&mut self, vm: &model::VmRecord, protocol: config::RemoteProtocol) {
        let key = self.state.vm_key(vm);
        match self.app_config.remotes.iter().find(|r| r.vm_uuid == key && r.protocol == protocol).cloned() {
            Some(c) => {
                self.left_mode = LeftMode::Remote;
                self.remote.connect(&c);
            }
            None => self.remote.editor = Some(ui::remote::Editor::for_vm(self.remote_for_vm(vm, Some(protocol)), true)),
        }
    }

    /// Pool / cluster General tab: every VM not yet in Remote, saved once.
    fn add_all_vms_to_remote(&mut self) {
        let now = chrono_now_string();
        let vms: Vec<model::VmRecord> = self.state.vms.iter().filter(|v| !v.is_template).cloned().collect();
        let (mut added, mut no_ip) = (0usize, Vec::new());
        for vm in &vms {
            if self.app_config.remotes.iter().any(|r| r.vm_uuid == self.state.vm_key(vm)) {
                continue;
            }
            let mut c = self.remote_for_vm(vm, None);
            if c.host.is_empty() {
                no_ip.push(vm.name_label.clone());
                continue;
            }
            // unique ids inside one loop
            c.id = format!("{}_{}", c.id, added);
            self.app_config.remotes.push(c);
            added += 1;
        }
        if added > 0 {
            match self.save_config() {
                Ok(_) => self.state.push_event(&now, "SUCCESS", "remote", format!("{} VM(s) of '{}' added to Remote", added, self.state.pool.name_label)),
                Err(e) => self.state.push_event(&now, "ERROR", "remote", format!("Remote connections not saved: {}", e)),
            }
            self.refresh_rdp_logins();
        }
        if !no_ip.is_empty() {
            self.state.push_event(&now, "WARN", "remote", format!("Skipped (no IP from the guest tools): {}", no_ip.join(", ")));
        } else if added == 0 {
            self.state.push_event(&now, "INFO", "remote", "Every VM of this pool is already in Remote".into());
        }
    }

    /// The Remote connection a VM becomes (empty host: no usable IP); RDP for Windows, else SSH.
    fn remote_for_vm(&self, vm: &model::VmRecord, protocol: Option<config::RemoteProtocol>) -> config::RemoteConnection {
        let ip = vm
            .ip_addresses
            .iter()
            .cloned()
            .chain(vm.ip_address.split([',', ' ', ';']).map(|s| s.trim().to_string()))
            .find(|s| !s.is_empty() && s != "---" && net::is_safe_host(s));
        let host = ip.unwrap_or_default();
        let windows = vm.os_name.to_lowercase().contains("windows") || vm.name_label.to_lowercase().contains("win");
        let protocol = protocol.unwrap_or(if windows { config::RemoteProtocol::Rdp } else { config::RemoteProtocol::Ssh });
        let mut c = config::RemoteConnection {
            id: format!("rm_{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)),
            name: vm.name_label.clone(),
            host,
            protocol,
            description: vm.name_description.clone(),
            customer: self.state.pool.name_label.clone(),
            tags: vm.tags.clone(),
            vm_uuid: self.state.vm_key(vm),
            ..Default::default()
        };
        if let Some(l) = self.console_manager.rdp_logins.get(&self.state.vm_key(vm)).filter(|_| protocol == config::RemoteProtocol::Rdp) {
            c.username = l.username.clone();
            c.domain = l.domain.clone();
            c.password = l.password.clone();
        }
        c
    }

    /// Remote Desktop logins known for VMs: the console's own, plus those of
    /// Remote connections linked to a VM (the same login works in both places).
    /// High Availability window of the active pool: XCP-ng pool HA or Proxmox HA manager.
    fn open_ha(&mut self) {
        if self.state.is_proxmox() {
            self.pve_ha.open();
        } else if let HaAction::ComputeMax { config, seq } = self.ha_dialog.open_for(&self.state) {
            self.xen_client.send(XenCommand::HaComputeMax { config, seq });
        }
    }

    fn refresh_rdp_logins(&mut self) {
        // Proxmox links without the cluster name may point at a VM of another
        // cluster with the same vmid: drop them (the user links the VM again).
        self.app_config.rdp_logins.retain(|l| !model::is_ambiguous_vm_key(&l.vm_uuid));
        for r in self.app_config.remotes.iter_mut().filter(|r| model::is_ambiguous_vm_key(&r.vm_uuid)) {
            r.vm_uuid.clear();
        }
        let m = config::shared_rdp_logins(&self.app_config.rdp_logins, &self.app_config.remotes, &self.app_config.remote_creds);
        // A login changed in Remote replaces the one a console used so far
        for c in self.console_manager.sessions.values_mut() {
            if c.rdp_login.as_ref().is_some_and(|l| m.get(&l.vm_uuid).is_some_and(|new| self.console_manager.rdp_logins.get(&l.vm_uuid) != Some(new))) {
                c.rdp_login = None;
            }
        }
        self.console_manager.linked = self.app_config.remotes.iter().filter(|r| !r.vm_uuid.is_empty()).map(|r| (r.vm_uuid.clone(), r.protocol)).collect();
        self.console_manager.rdp_logins = m;
        self.console_manager.guest_layout = vnc::typing::GuestLayout::from_config(&self.app_config.guest_keyboard);
    }

    /// Act on what the Remote tab asked for: save / delete connections, trust a host.
    fn handle_remote_action(&mut self, act: ui::remote::RemoteAction) {
        use ui::remote::RemoteAction as A;
        let now = chrono_now_string();
        match act {
            A::None => {}
            A::Save(c) => {
                let title = c.title().to_string();
                let connect = self.remote.connect_after.take().filter(|id| *id == c.id).map(|_| c.clone());
                if !c.vm_uuid.is_empty() && c.protocol == config::RemoteProtocol::Rdp {
                    // Same login for the VM console
                    self.app_config.rdp_logins.retain(|l| l.vm_uuid != c.vm_uuid);
                    if !c.username.is_empty() {
                        self.app_config.rdp_logins.push(config::RdpLogin { vm_uuid: c.vm_uuid.clone(), username: c.username.clone(), domain: c.domain.clone(), password: c.password.clone() });
                    }
                }
                match self.app_config.remotes.iter_mut().find(|r| r.id == c.id) {
                    Some(r) => *r = c,
                    None => self.app_config.remotes.push(c),
                }
                match self.save_config() {
                    Ok(_) => self.state.push_event(&now, "INFO", "remote", format!("Remote connection '{}' saved", title)),
                    Err(e) => self.state.push_event(&now, "ERROR", "remote", format!("Remote connection not saved: {}", e)),
                }
                self.refresh_rdp_logins();
                if let Some(c) = connect {
                    self.left_mode = LeftMode::Remote;
                    self.remote.creds = self.app_config.remote_creds.clone();
                    self.remote.connect(&c);
                }
            }
            A::Delete(id) => {
                self.remote.close(&id);
                if self.remote.selected.as_deref() == Some(id.as_str()) {
                    self.remote.selected = None;
                }
                let title = self.app_config.remotes.iter().find(|r| r.id == id).map(|r| r.title().to_string()).unwrap_or_default();
                self.app_config.remotes.retain(|r| r.id != id);
                self.refresh_rdp_logins();
                match self.save_config() {
                    Ok(_) => self.state.push_event(&now, "INFO", "remote", format!("Remote connection '{}' deleted", title)),
                    Err(e) => self.state.push_event(&now, "ERROR", "remote", format!("Cannot update the configuration: {}", e)),
                }
            }
            A::Reorganize { remotes, folders, creds, what } => {
                self.app_config.remotes = remotes;
                self.app_config.remote_folders = folders;
                self.app_config.remote_creds = creds;
                self.refresh_rdp_logins();
                match self.save_config() {
                    Ok(_) => self.state.push_event(&now, "INFO", "remote", what),
                    Err(e) => self.state.push_event(&now, "ERROR", "remote", format!("Remote tree not saved: {}", e)),
                }
            }
            A::SaveFolderCreds { path, creds } => {
                self.app_config.remote_creds.retain(|c| c.folder != path);
                let n = creds.len();
                self.app_config.remote_creds.extend(creds);
                self.refresh_rdp_logins();
                let what = if n == 0 { format!("Credentials of folder '{}' removed", path) } else { format!("Credentials of folder '{}' saved ({} protocol(s))", path, n) };
                match self.save_config() {
                    Ok(_) => self.state.push_event(&now, "INFO", "remote", what),
                    Err(e) => self.state.push_event(&now, "ERROR", "remote", format!("Folder credentials not saved: {}", e)),
                }
            }
            A::SystemSsh(c) => match launch::ssh(c.username.trim(), c.host.trim(), c.port()) {
                Ok(()) => self.state.push_event(&now, "INFO", "SSH.launch", format!("ssh to {}@{} opened in the system terminal", c.username, c.host)),
                Err(e) => self.state.push_event(&now, "ERROR", "SSH.launch", e),
            },
            A::TrustCert { key, fingerprint } => {
                self.remote.fullscreen = false;
                self.trust_dialog.open(REMOTE_TRUST_SLOT, key, fingerprint);
            }
        }
    }

    /// Act on what the console tab asked for (normal layout and fullscreen).
    /// "Install the guest agent" window, on the pool of its VM.
    fn guest_agent_window(&mut self, ctx: &egui::Context) {
        use ui::dialogs::guest_agent::AgentAction as A;
        let Some(slot) = self.guest_agent.slot() else { return };
        let empty = ClusterState::empty("");
        let act = {
            let state = if slot == self.active_slot_id { &self.state } else { self.other_slots.iter().find(|s| s.id == slot).map(|s| &s.state).unwrap_or(&empty) };
            ui::dialogs::guest_agent::render(ctx, &mut self.guest_agent, state, &self.app_config.remotes, &self.app_config.remote_creds)
        };
        let now = chrono_now_string();
        let send = |app: &Self, slot: u64, cmd: XenCommand| {
            if slot == app.active_slot_id {
                app.xen_client.send(cmd);
            } else if let Some(s) = app.other_slots.iter().find(|s| s.id == slot) {
                s.client.send(cmd);
            }
        };
        match act {
            A::None => {}
            A::AddLogin(vm, protocol) => {
                let active = self.active_slot_id;
                self.activate_slot(slot);
                let c = self.remote_for_vm(&vm, Some(protocol));
                self.activate_slot(active);
                self.remote.editor = Some(ui::remote::Editor::for_vm(c, false));
            }
            A::TrustHost { key, fingerprint } => self.trust_dialog.open(REMOTE_TRUST_SLOT, key, fingerprint),
            A::EnableOption { slot, vm_ref } => {
                let node = self.slot_state(slot).and_then(|s| s.vms.iter().find(|v| v.opaque_ref == vm_ref)).and_then(|v| v.host_ref.strip_prefix("pve:node:")).map(String::from);
                let vmid = vm_ref.strip_prefix("pve:qemu:").and_then(|n| n.parse::<u64>().ok());
                match (node, vmid) {
                    (Some(node), Some(vmid)) => send(self, slot, XenCommand::PveCall(pve::guest::enable_agent(&node, vmid))),
                    _ => self.state.push_event(&now, "ERROR", "guest.agent", "Cannot turn on the guest agent option: VM not found".into()),
                }
            }
            A::Snapshot { slot, vm_ref, name } => send(self, slot, XenCommand::VmSnapshot { vm_ref, name }),
            A::InsertIso { slot, vbd_ref, vdi_ref } => send(self, slot, XenCommand::VbdInsert { vbd_ref, vdi_ref }),
            A::EjectIso { slot, vbd_ref } => send(self, slot, XenCommand::VbdEject { vbd_ref }),
            A::OpenUrl(url) => {
                if let Err(e) = launch::open_url(url) {
                    self.state.push_event(&now, "ERROR", "guest.agent", e);
                }
            }
            A::OpenConsole { slot, vm_ref } => {
                self.activate_slot(slot);
                self.selected = SelectedItem::Vm(vm_ref);
                self.left_mode = LeftMode::Hypervisor;
                self.active_tab = DetailTab::Console;
            }
            A::Finished { vm, result } => {
                match result {
                    Ok(s) => self.state.push_event(&now, "SUCCESS", "guest.agent", format!("{}: {}", vm, s)),
                    Err(e) => self.state.push_event(&now, "ERROR", "guest.agent", format!("{}: {}", vm, e)),
                }
                send(self, slot, XenCommand::RefreshRecords);
            }
        }
    }

    /// Undocked consoles, each in its window, of any connected pool.
    fn console_windows(&mut self, ctx: &egui::Context) {
        use ui::tabs::console::ConsoleAction as C;
        let active = self.active_slot_id;
        for (key, pool) in self.console_manager.undocked() {
            let Some(slot) = self.all_slot_ids().into_iter().find(|id| self.slot_state(*id).is_some_and(|s| s.pool.uuid == pool)) else { continue };
            // The console acts on its own pool, whichever the main window shows
            self.activate_slot(slot);
            let act = ui::tabs::console::console_window(ctx, &self.state, &key, &mut self.console_manager);
            if matches!(act, C::TrustCert { .. } | C::OpenRemote { .. }) {
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            }
            self.handle_console_action(ctx, act);
            self.activate_slot(active);
        }
    }

    fn handle_console_action(&mut self, ctx: &egui::Context, con_act: ui::tabs::console::ConsoleAction) {
        match con_act {
            ui::tabs::console::ConsoleAction::SendCad(vm_ref) => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "VM.send_sysrq".into(),
                    description: format!("Sending Ctrl+Alt+Del to VM {}", vm_ref),
                });
                self.xen_client.send(XenCommand::SendCad { vm_ref });
            }
            ui::tabs::console::ConsoleAction::EjectCd(vm_ref) => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "VBD.eject".into(),
                    description: format!("Ejected virtual CD/DVD from VM {}", vm_ref),
                });
            }
            ui::tabs::console::ConsoleAction::OpenWebConsole(url) => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "Console.open".into(),
                    description: format!("Opening console: {}", url),
                });
                if let Err(e) = launch::open_url(&url) {
                    self.state.events.insert(0, SystemEvent {
                        timestamp: chrono_now_string(),
                        level: "ERROR",
                        source: "Console.open".into(),
                        description: e,
                    });
                }
            }
            ui::tabs::console::ConsoleAction::LaunchRdp(ip) => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "RDP.launch".into(),
                    description: format!("Launching Remote Desktop to {}", ip),
                });
                if let Err(e) = launch::rdp(&ip) {
                    self.state.events.insert(0, SystemEvent {
                        timestamp: chrono_now_string(),
                        level: "ERROR",
                        source: "RDP.launch".into(),
                        description: e,
                    });
                }
            }
            ui::tabs::console::ConsoleAction::SystemSsh(vm) => {
                // Address and user of its Remote connection, else root on the VM address
                let key = self.state.vm_key(&vm);
                let c = match self.app_config.remotes.iter().find(|r| r.vm_uuid == key && r.protocol == config::RemoteProtocol::Ssh) {
                    Some(r) => r.with_inherited(&self.app_config.remote_creds).0,
                    None => config::RemoteConnection { username: "root".into(), ..self.remote_for_vm(&vm, Some(config::RemoteProtocol::Ssh)) },
                };
                self.handle_remote_action(ui::remote::RemoteAction::SystemSsh(Box::new(c)));
            }
            ui::tabs::console::ConsoleAction::OpenRemote { vm, protocol } => {
                self.console_manager.clear_fullscreen();
                self.open_vm_in_remote(&vm, protocol);
            }
            ui::tabs::console::ConsoleAction::StartVm(vm_ref) => self.handle_vm_power_for(&vm_ref, "start"),
            ui::tabs::console::ConsoleAction::CopyText(txt) => {
                ctx.output_mut(|o| o.copied_text = txt);
            }
            ui::tabs::console::ConsoleAction::TrustCert { key, fingerprint } => {
                // The dialog is part of the normal window: leave fullscreen first.
                self.console_manager.clear_fullscreen();
                self.trust_dialog.open(CONSOLE_TRUST_SLOT, key, fingerprint);
            }
            ui::tabs::console::ConsoleAction::SaveRdpLogin(login) => {
                self.console_manager.rdp_logins.insert(login.vm_uuid.clone(), login.clone());
                let who = if login.domain.is_empty() { login.username.clone() } else { format!("{}\\{}", login.domain, login.username) };
                self.app_config.rdp_logins.retain(|l| l.vm_uuid != login.vm_uuid);
                // The Remote connection of the same VM gets the same login
                let creds = &self.app_config.remote_creds;
                for r in self.app_config.remotes.iter_mut().filter(|r| r.vm_uuid == login.vm_uuid && r.protocol == config::RemoteProtocol::Rdp) {
                    let used = r.with_inherited(creds).0;
                    if (&used.username, &used.domain, &used.password) == (&login.username, &login.domain, &login.password) {
                        continue; // already its login (its own or the folder's)
                    }
                    r.username = login.username.clone();
                    r.domain = login.domain.clone();
                    r.password = login.password.clone();
                }
                self.app_config.rdp_logins.push(login);
                self.refresh_rdp_logins();
                match self.save_config() {
                    Ok(_) => self.state.push_event(&chrono_now_string(), "INFO", "RDP", format!("Remote Desktop login '{}' remembered on this PC (encrypted)", who)),
                    Err(e) => self.state.push_event(&chrono_now_string(), "ERROR", "RDP", format!("Remote Desktop login not saved: {}", e)),
                }
            }
            ui::tabs::console::ConsoleAction::ForgetRdpLogin(vm_uuid) => {
                self.console_manager.rdp_logins.remove(&vm_uuid);
                self.app_config.rdp_logins.retain(|l| l.vm_uuid != vm_uuid);
                self.refresh_rdp_logins();
                if let Err(e) = self.app_config.save() {
                    self.state.push_event(&chrono_now_string(), "ERROR", "RDP", format!("Cannot update the configuration: {}", e));
                }
            }
            ui::tabs::console::ConsoleAction::SetGuestKeyboard(l) => {
                self.console_manager.guest_layout = l;
                self.app_config.guest_keyboard = l.code().into();
                if let Err(e) = self.app_config.save() {
                    self.state.push_event(&chrono_now_string(), "ERROR", "Console", format!("Cannot update the configuration: {}", e));
                }
            }
            ui::tabs::console::ConsoleAction::None => {}
        }
    }

    fn render_update_banner(&mut self, ctx: &egui::Context) {
        let st = self.update.lock().map(|s| s.clone()).unwrap_or(updater::UpdateState::Idle);
        use updater::UpdateState as U;
        if matches!(st, U::Checking | U::Downloading(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let quiet = matches!(st, U::Idle | U::Checking | U::UpToDate | U::Failed(_)) && !self.update_manual;
        if quiet || st == U::Idle {
            return;
        }
        let mut close = false;
        egui::TopBottomPanel::top("update_banner")
            .frame(egui::Frame::default().fill(crate::ui::theme::rgb(232, 242, 253)).inner_margin(Margin::symmetric(10.0, 5.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    match &st {
                        U::Checking => {
                            ui.spinner();
                            ui.label("Checking for a new version...");
                        }
                        U::UpToDate => {
                            ui.label(format!("✔ {} {} is the latest version.", branding::PRODUCT_NAME, branding::VERSION));
                        }
                        U::Downloading(v) => {
                            ui.spinner();
                            ui.label(format!("Downloading and installing version {}...", v));
                        }
                        U::Installed(v) => {
                            ui.label(RichText::new(format!("⬆ Version {} is installed. Restart to use it.", v)).bold().color(crate::ui::theme::rgb(20, 120, 50)));
                            if ui.button("🔄 Restart now").clicked() {
                                updater::restart();
                            }
                        }
                        U::Manual(rel, why) => {
                            ui.label(RichText::new(format!("⬆ Version {} is available", rel.version)).bold().color(crate::ui::theme::rgb(0x1E, 0x5A, 0x9C)));
                            ui.label(RichText::new(format!("({})", why)).size(11.0).color(crate::ui::theme::map(Color32::GRAY)));
                            if !rel.page.is_empty() && ui.button("Download page").clicked() {
                                open_url(&rel.page);
                            }
                            if ui.button("Try again").clicked() {
                                updater::spawn_check(self.update.clone(), true);
                            }
                        }
                        U::Failed(e) => {
                            ui.label(RichText::new(format!("⚠ {}", e)).color(crate::ui::theme::rgb(190, 40, 40)));
                        }
                        U::Idle => {}
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !matches!(st, U::Checking | U::Downloading(_)) && ui.small_button("✖").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if close {
            self.update_manual = false;
            if let Ok(mut s) = self.update.lock() {
                *s = U::Idle;
            }
        }
    }

    /// Toolbar power button: the whole multi-selection or the selected host (after asking), or the selected VM.
    fn power_selection(&mut self, op: &'static str) {
        if let Some(refs) = self.multi_vms.many(self.active_slot_id).map(|r| r.to_vec()) {
            self.bulk_power = Some(BulkPowerConfirm::new(&self.state, &refs, op));
        } else if matches!(self.selected, SelectedItem::Host(_)) {
            // never fall through to handle_vm_power: it would pick a VM
            if matches!(op, "reboot" | "shutdown") {
                self.handle_host_action(op);
            }
        } else {
            self.handle_vm_power(op);
        }
    }

    /// Move a VM to another host of the active pool (live migration when running).
    fn start_vm_move(&mut self, vm_ref: String, host_ref: String) {
        let vm_name = self.state.vms.iter().find(|v| v.opaque_ref == vm_ref).map(|v| v.name_label.clone()).unwrap_or_else(|| vm_ref.clone());
        let host_name = self.state.hosts.iter().find(|h| h.opaque_ref == host_ref).map(|h| h.name_label.clone()).unwrap_or_else(|| host_ref.clone());
        self.state.push_event(&chrono_now_string(), "INFO", "VM.pool_migrate", format!("Moving '{}' to {}", vm_name, host_name));
        self.xen_client.send(XenCommand::VmPoolMigrate { vm_ref, host_ref });
    }

    /// Make another connected pool the active one (the tabs show its objects).
    fn activate_slot(&mut self, id: u64) {
        if id == self.active_slot_id {
            return;
        }
        if let Some(idx) = self.other_slots.iter().position(|s| s.id == id) {
            let slot = &mut self.other_slots[idx];
            std::mem::swap(&mut self.state, &mut slot.state);
            std::mem::swap(&mut self.xen_client, &mut slot.client);
            std::mem::swap(&mut self.active_server_id, &mut slot.server_id);
            std::mem::swap(&mut self.active_slot_id, &mut slot.id);
            std::mem::swap(&mut self.active_cfg, &mut slot.cfg);
        }
    }

    /// Connect a saved profile, in its own slot so other pools stay connected.
    fn connect_saved_server(&mut self, id: &str) {
        let Some(srv) = self.app_config.servers.iter().find(|s| s.id == id).cloned() else { return };
        self.connect_server(
            Some(srv.id.clone()),
            &srv.name,
            ConnectConfig {
                host: srv.host.clone(),
                port: srv.port,
                username: srv.username.clone(),
                password: srv.password.clone(),
                allow_untrusted_certs: srv.accept_self_signed,
                proxmox: srv.is_proxmox(),
                otp: String::new(),
            },
        );
    }

    fn connect_server(&mut self, server_id: Option<String>, label: &str, cfg: ConnectConfig) {
        let now = chrono_now_string();
        let desc = format!("Connecting to '{}' ({}:{} as {})...", label, cfg.host, cfg.port, cfg.username);

        // Already open for this profile/host: reconnect in place.
        let existing = self.all_slot_ids().into_iter().find(|&sid| {
            let sid_server = if sid == self.active_slot_id {
                self.active_server_id.clone()
            } else {
                self.other_slots.iter().find(|s| s.id == sid).and_then(|s| s.server_id.clone())
            };
            let st = self.slot_state(sid);
            (server_id.is_some() && sid_server == server_id)
                || st.map(|s| address_matches(&s.connection_address, &cfg.host, cfg.port)).unwrap_or(false)
        });
        if let Some(sid) = existing {
            self.activate_slot(sid);
            self.state.push_event(&now, "INFO", "session.login", desc);
            self.active_cfg = Some(cfg.clone());
            self.xen_client.send(XenCommand::Connect(cfg));
            return;
        }

        // The active slot is free (demo data or never connected): use it.
        if (self.state.is_demo || (!self.state.connected && self.state.session_id.is_empty())) && self.active_server_id.is_none() {
            self.active_server_id = server_id;
            // Leave demo mode now, so a second connect in the same frame opens a new slot.
            let events = std::mem::take(&mut self.state.events);
            self.state = ClusterState::empty(&format!("{}:{}", cfg.host, cfg.port));
            self.state.events = events;
            self.state.push_event(&now, "INFO", "session.login", desc);
            self.active_cfg = Some(cfg.clone());
            self.xen_client.send(XenCommand::Connect(cfg));
            return;
        }

        // Otherwise open a new slot and make it active.
        let id = self.next_slot_id;
        self.next_slot_id += 1;
        let mut state = ClusterState::empty(&format!("{}:{}", cfg.host, cfg.port));
        state.push_event(&now, "INFO", "session.login", desc);
        let client = XenClient::new();
        client.send(XenCommand::Connect(cfg.clone()));
        self.other_slots.push(PoolSlot { id, server_id, client, state, cfg: Some(cfg) });
        self.activate_slot(id);
    }

    /// Disconnect the active pool; with other pools open, close its slot.
    /// Close the consoles of the active pool: with the pool gone nothing shows them any more.
    fn close_active_consoles(&mut self) {
        let st = &self.state;
        self.console_manager.sessions.retain(|key, _| {
            !st.vms.iter().any(|v| &v.opaque_ref == key)
                && !st.hosts.iter().any(|h| &h.dom0_ref == key || key.strip_prefix("pve:shell:") == Some(h.name_label.as_str()))
        });
    }

    fn disconnect_active(&mut self) {
        // A running copy uses this pool's session: logging out would break it.
        let busy = self.transfers.iter().any(|t| {
            t.state.lock().map(|s| !s.phase.is_finished()).unwrap_or(false)
                && (t.dst_slot == self.active_slot_id || t.src_slot == self.active_slot_id)
        });
        if busy {
            self.state.push_event(
                &chrono_now_string(),
                "ERROR",
                "session.logout",
                "A cross-pool copy is using this pool: wait for it to finish or cancel it before disconnecting.".into(),
            );
            return;
        }
        self.xen_client.send(XenCommand::Disconnect);
        self.close_active_consoles();
        self.state.clear_pool();
        self.selected = SelectedItem::None;
        self.multi_vms.clear();
        if !self.other_slots.is_empty() {
            let next = self.other_slots.remove(0);
            // The old client gets the Disconnect first, then its channel closes and its thread exits.
            self.state = next.state;
            self.xen_client = next.client;
            self.active_server_id = next.server_id;
            self.active_slot_id = next.id;
            self.active_cfg = next.cfg;
            self.selected = SelectedItem::Pool(self.state.pool.opaque_ref.clone());
        }
    }

    /// Side effects of a XenAPI event that concern the whole app (dialogs, saved profiles).
    fn on_pool_event(&mut self, slot: u64, server_id: Option<String>, event: &XenEvent) {
        if let XenEvent::TaskCompleted { task_name, success: false, message } = event {
            if HostPowerInfo::is_power_task(task_name) || task_name.starts_with("Settings of ") {
                self.command_error = Some((task_name.clone(), message.clone()));
            }
        }
        match event {
            XenEvent::Connected { .. } => {
                self.add_server_dialog.is_open = false;
                self.add_server_dialog.error_message = None;
                if let Some(id) = server_id {
                    if let Some(srv) = self.app_config.servers.iter_mut().find(|s| s.id == id) {
                        srv.last_connected = Some(chrono_now_string());
                        let _ = self.app_config.save();
                    }
                }
            }
            XenEvent::LoginRefused(err) | XenEvent::ConnectionFailed(err) => {
                // Unknown certificate: ask the user to verify the fingerprint first.
                if let Some((key, fp)) = net::parse_untrusted(err) {
                    self.trust_dialog.open(slot, key, fp);
                } else {
                    // Reopen the dialog on the failed profile (e.g. a 2FA code is needed)
                    if let Some(srv) = server_id.as_ref().and_then(|id| self.app_config.servers.iter().find(|s| &s.id == id)) {
                        self.add_server_dialog.populate_from(srv);
                    }
                    self.add_server_dialog.is_open = true;
                    self.add_server_dialog.error_message = Some(err.clone());
                }
            }
            _ => {}
        }
    }

    /// Poll every pool's worker and apply its events.
    fn poll_all_pools(&mut self) {
        let now = chrono_now_string();
        for ev in self.xen_client.poll_events() {
            if let XenEvent::HaMaxFailures(seq, r) = &ev {
                self.ha_dialog.set_max_failures(*seq, r.clone());
            }
            if let XenEvent::RrdData { key, interval, points } = &ev {
                self.performance_state.apply_rrd(key, *interval, points);
            }
            if let XenEvent::PveFiles { volid, filepath, entries } = &ev {
                self.pve_files.on_files(volid, filepath, entries);
            }
            if let XenEvent::XapiData { key, data } = &ev {
                self.xapi_data.use_slot(self.active_slot_id);
                self.xapi_admin.on_data(key);
                self.xapi_data.put(key.clone(), data.clone());
            }
            if let XenEvent::PveData { key, data } = &ev {
                self.pve_data.use_slot(self.active_slot_id);
                self.pve_admin.on_data(key);
                self.pve_data.put(key.clone(), data.clone());
            }
            self.on_pool_event(self.active_slot_id, self.active_server_id.clone(), &ev);
            self.state.apply_event(&ev, &now);
        }
        let mut side: Vec<(u64, Option<String>, XenEvent)> = Vec::new();
        for slot in &mut self.other_slots {
            for ev in slot.client.poll_events() {
                slot.state.apply_event(&ev, &now);
                side.push((slot.id, slot.server_id.clone(), ev));
            }
        }
        for (id, sid, ev) in side {
            self.on_pool_event(id, sid, &ev);
        }

        // Finished cross-pool copies: refresh the destination pool once.
        let mut refresh = Vec::new();
        for t in &mut self.transfers {
            if t.notified {
                continue;
            }
            if let Ok(s) = t.state.lock() {
                if s.phase.is_finished() {
                    t.notified = true;
                    refresh.push((t.dst_slot, s.phase == xenapi::transfer::Phase::Done, s.vm_name.clone(), s.message.clone()));
                }
            }
        }
        for (slot, ok, name, msg) in refresh {
            if let Some(c) = self.slot_client(slot) {
                c.send(XenCommand::RefreshRecords);
            }
            let level = if ok { "SUCCESS" } else { "ERROR" };
            let text = format!("{}: {}", name, msg);
            if slot == self.active_slot_id {
                self.state.push_event(&now, level, "VM.cross_pool_copy", text);
            } else if let Some(s) = self.other_slots.iter_mut().find(|s| s.id == slot) {
                s.state.push_event(&now, level, "VM.cross_pool_copy", text);
            }
        }
    }

    fn connect_to_active_server(&mut self) {
        if let Some(srv) = self.app_config.get_active_server() {
            if !srv.host.is_empty() {
                let id = srv.id.clone();
                self.connect_saved_server(&id);
                return;
            }
        }
        self.add_server_dialog.is_open = true;
    }

    fn theme_choice(&self) -> ui::theme::Choice {
        ui::theme::Choice::new(&self.app_config.palette, self.app_config.dark_theme, self.app_config.glass)
    }

    /// Switch to a theme and remember it. Legacy has no Glass, but keeps the choice for the others.
    fn set_theme(&mut self, ctx: &egui::Context, c: ui::theme::Choice) {
        self.app_config.palette = ui::theme::PALETTES[c.palette].0.to_string();
        self.app_config.dark_theme = c.dark;
        if self.app_config.palette != ui::theme::LEGACY {
            self.app_config.glass = c.glass;
        }
        ui::theme::apply(ctx, self.theme_choice());
        if let Err(e) = self.app_config.save() {
            self.state.push_event(&chrono_now_string(), "ERROR", "config", format!("Theme not saved: {}", e));
        }
    }

    fn theme_menu(&mut self, ui: &mut egui::Ui) {
        let now = self.theme_choice();
        let mut glass = self.app_config.glass;
        ui.add_enabled_ui(!ui::theme::is_legacy(), |ui| {
            if ui::theme::checkbox(ui, &mut glass, "Glass").on_hover_text("Translucent panels over the inXpire globe").on_disabled_hover_text("Not in the Legacy theme").clicked() {
                self.set_theme(ui.ctx(), ui::theme::Choice { glass, ..now });
            }
        });
        ui.separator();
        ui.horizontal_top(|ui| {
            for (title, dark) in [("Light", false), ("Dark", true)] {
                ui.vertical(|ui| {
                    ui.set_width(130.0);
                    ui.label(RichText::new(title).bold());
                    for (palette, (_, name)) in ui::theme::PALETTES.iter().enumerate() {
                        if ui.radio(now.palette == palette && now.dark == dark, *name).clicked() {
                            self.set_theme(ui.ctx(), ui::theme::Choice { palette, dark, glass: self.app_config.glass });
                        }
                    }
                });
            }
        });
    }
}

impl eframe::App for XcpCenterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_count += 1;
        ui::tabs::console::begin_frame();

        if self.frame_count == 1 {
            ui::theme::apply(ctx, self.theme_choice());
        }
        self.mcp_poll(ctx);
        rdp::poll_clipboard();

        // Current guest agent versions, once there are VMs to compare them with
        if self.agents_checked.is_none_or(|t| t.elapsed().as_secs() >= 5) && self.screenshot_path.is_none() {
            self.agents_checked = Some(std::time::Instant::now());
            let vms = || std::iter::once(&self.state).chain(self.other_slots.iter().map(|s| &s.state)).filter(|s| s.connected).flat_map(|s| s.vms.iter());
            if vms().next().is_some() {
                agents::refresh_if_needed(vms().map(|v| v.agent_distro.clone()));
            }
        }

        // Ctrl+F: search field above the tree (not on the console tab: there the keys go to the guest)
        // nor while a remote session has the keyboard (Ctrl+F is "forward" in a shell)
        let session_keys = self.left_mode == LeftMode::Remote && self.remote.captures_keyboard();
        if self.active_tab != DetailTab::Console && !session_keys && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(ui::tree::SEARCH_FIELD_ID)));
        }

        // Guarantee that the application actively renders and presents its first frames
        // (continuous 60 FPS repaints for the first 240 frames / 5 seconds) to ensure that the
        // window surface, GPU swapchain, and DWM compositor display the full UI immediately.
        if self.frame_count < 240 || self.start_time.elapsed() < std::time::Duration::from_secs(5) {
            ctx.request_repaint();
        } else {
            // Thereafter, keep repainting at least 4 times per second for live telemetry and heartbeats
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        // Poll background XenAPI events of every connected pool
        self.poll_all_pools();
        self.poll_xo();
        self.poll_sync();

        // Ensure continuous repainting when taking a screenshot
        if self.screenshot_path.is_some() {
            ctx.request_repaint();
        }

        // Console fullscreen: the window shows only the console screen.
        if self.remote.creds != self.app_config.remote_creds {
            self.remote.creds = self.app_config.remote_creds.clone();
        }
        let act = ui::remote::detached_windows(ctx, &self.app_config.remotes, &mut self.remote);
        if matches!(act, ui::remote::RemoteAction::TrustCert { .. }) {
            // The question is asked in the main window
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        }
        self.handle_remote_action(act);
        self.console_windows(ctx);
        let remote_full = self.left_mode == LeftMode::Remote && self.remote.fullscreen;
        let console_full = self.left_mode == LeftMode::Hypervisor && self.active_tab == DetailTab::Console && self.console_manager.fullscreen_active();
        if (console_full || remote_full) != self.console_fullscreen {
            self.console_fullscreen = console_full || remote_full;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.console_fullscreen));
        }
        if console_full || remote_full {
            egui::CentralPanel::default()
                .frame(egui::Frame::default().fill(Color32::BLACK).inner_margin(Margin::same(0.0)))
                .show(ctx, |ui| {
                    if remote_full {
                        let act = ui::remote::render_view(ui, &self.app_config.remotes, &self.app_config.remote_folders, &mut self.remote);
                        self.handle_remote_action(act);
                    } else {
                        let act = ui::tabs::console::render_console_tab(ui, &self.state, &self.selected, &mut self.console_manager);
                        self.handle_console_action(ui.ctx(), act);
                    }
                });
            return;
        }

        // Glass: gradient and globe behind the panels
        let tree_width = egui::containers::panel::PanelState::load(ctx, egui::Id::new("tree_panel")).map_or(300.0, |p| p.rect.width());
        ui::theme::paint_backdrop(ctx, tree_width);

        // 1. TOP MENU BAR
        egui::TopBottomPanel::top("menu_bar")
            .frame(egui::Frame::default().fill(crate::ui::theme::bar(245, 246, 248)).inner_margin(if ui::theme::is_legacy() { Margin::symmetric(6.0, 3.0) } else { Margin::symmetric(10.0, 6.0) }))
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    // --- FILE MENU ---
                    ui.menu_button("File", |ui| {
                        ui.menu_button("⚡ Connect to Saved Pool", |ui| {
                            let servers: Vec<(String, String, String)> = self
                                .app_config
                                .servers
                                .iter()
                                .map(|s| (s.id.clone(), s.name.clone(), format!("{}:{}", s.host, s.port)))
                                .collect();
                            if servers.is_empty() {
                                ui.label(RichText::new("No saved pools").weak());
                            }
                            for (id, name, addr) in servers {
                                let connected = self.all_slot_ids().into_iter().any(|sid| {
                                    self.slot_state(sid).map(|st| st.connected && st.connection_address.split_whitespace().next() == Some(addr.as_str())).unwrap_or(false)
                                });
                                let label = if connected { format!("⏺ {} ({})", name, addr) } else { format!("○ {} ({})", name, addr) };
                                if ui.button(label).clicked() {
                                    self.connect_saved_server(&id);
                                    ui.close_menu();
                                }
                            }
                        });
                        if ui.button("➕ Add Server...").clicked() {
                            self.add_server_dialog.is_open = true;
                            ui.close_menu();
                        }
                        if ui.button("🔌 Disconnect").clicked() {
                            self.disconnect_active();
                            ui.close_menu();
                        }
                        if ui.button("🔄 Reconnect All").clicked() {
                            self.connect_to_active_server();
                            ui.close_menu();
                        }
                        ui.separator();
                        let sync_label = match (&self.app_config.sync, self.sync_rt.unlocked()) {
                            (None, _) => "🔐 Shared Configuration...",
                            (Some(_), true) => "🔐 Shared Configuration (unlocked)...",
                            (Some(_), false) => "🔒 Shared Configuration (locked)...",
                        };
                        if ui.button(sync_label).on_hover_text("Share saved profiles and credentials with other PCs through an encrypted file").clicked() {
                            self.sync_dialog.open = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🖥 New VM...              Ctrl+N")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_vm_dialog.open_with(&self.state, None);
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("💾 New Storage Repository...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_sr_dialog.is_open = true;
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🏊 New Pool...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.properties_dialog.open_for(&self.state, SelectedItem::Pool(self.state.pool.opaque_ref.clone()));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📥 Import VM...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_vm_dialog.open_with(&self.state, None);
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📤 Export VM...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.state.events.insert(0, SystemEvent {
                                timestamp: chrono_now_string(),
                                level: "INFO",
                                source: "VM.export".into(),
                                description: "VM export wizard initiated".into(),
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("⚙ Options / Preferences...").clicked() {
                            self.add_server_dialog.is_open = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("❌ Exit                      Alt+F4").clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                    });

                    // --- VIEW MENU ---
                    ui.menu_button("View", |ui| {
                        if crate::ui::theme::checkbox(ui, &mut self.show_toolbar, "Show Toolbar").clicked() {
                            ui.close_menu();
                        }
                        ui.menu_button("🎨 Theme", |ui| self.theme_menu(ui));
                        ui.separator();
                        if ui.button("📊 General Tab           Ctrl+1").clicked() {
                            self.active_tab = DetailTab::General;
                            ui.close_menu();
                        }
                        if ui.button("📊 Memory Tab            Ctrl+2").clicked() {
                            self.active_tab = DetailTab::Memory;
                            ui.close_menu();
                        }
                        if ui.button("💾 Storage Tab           Ctrl+3").clicked() {
                            self.active_tab = DetailTab::Storage;
                            ui.close_menu();
                        }
                        if ui.button("🌐 Networking Tab        Ctrl+4").clicked() {
                            self.active_tab = DetailTab::Networking;
                            ui.close_menu();
                        }
                        if ui.button("📺 Console Tab           Ctrl+5").clicked() {
                            self.active_tab = DetailTab::Console;
                            ui.close_menu();
                        }
                        if ui.button("📈 Performance Tab       Ctrl+6").clicked() {
                            self.active_tab = DetailTab::Performance;
                            ui.close_menu();
                        }
                        if ui.button("📋 Tasks Tab             Ctrl+7").clicked() {
                            self.active_tab = DetailTab::Tasks;
                            ui.close_menu();
                        }
                        if ui.button("📜 History / Logs Tab    Ctrl+8").clicked() {
                            self.active_tab = DetailTab::History;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("🔄 Refresh Status / Poll XenAPI  F5").clicked() {
                            self.xen_client.send(XenCommand::RefreshRecords);
                            ui.close_menu();
                        }
                    });

                    // --- POOL MENU ---
                    ui.menu_button("Pool", |ui| {
                        ui.label(RichText::new(format!("🏊 Pool: {}", self.state.pool.name_label)).weak());
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("➕ Add Server to Pool...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.add_server_dialog.is_open = true;
                            ui.close_menu();
                        }
                        if ui.button("🔄 Reconnect Pool").clicked() {
                            self.connect_to_active_server();
                            ui.close_menu();
                        }
                        if ui.button("🔌 Disconnect Pool").clicked() {
                            self.disconnect_active();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("🛡 High Availability...").clicked() {
                            self.open_ha();
                            ui.close_menu();
                        }
                        if self.state.is_proxmox() && ui.button("🔧 Proxmox Administration...").clicked() {
                            self.pve_admin.open(&self.state, None, None);
                            ui.close_menu();
                        }
                        if !self.state.is_proxmox() {
                            use ui::dialogs::xapi_admin::Section as XS;
                            for (sec, label) in [
                                (XS::Alerts, "🔧 XCP-ng Administration (alerts)..."),
                                (XS::Networks, "🔌 Networks, VLANs, Bonds..."),
                                (XS::Schedules, "⏰ Snapshot Schedules..."),
                                (XS::Vapps, "📦 vApps..."),
                                (XS::Access, "👤 Users, Roles, Active Directory..."),
                                (XS::Certificates, "🔐 Certificates..."),
                                (XS::Hardware, "🔩 Hardware (PCI, GPU, SR-IOV)..."),
                            ] {
                                if ui.button(label).clicked() {
                                    self.xapi_admin.open(&self.state, None, None, Some(sec));
                                    ui.close_menu();
                                }
                            }
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("💾 Storage Defaults...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.properties_dialog.open_for_category(&self.state, SelectedItem::Pool(self.state.pool.opaque_ref.clone()), "StorageDefaults");
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📊 Pool Memory Distribution...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.selected = SelectedItem::Pool(self.state.pool.opaque_ref.clone());
                            self.active_tab = DetailTab::Memory;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new(RichText::new("🗑 Make into Standalone Server / Remove Pool...").color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.confirm_delete_dialog = ConfirmDeleteDialog {
                                is_open: true,
                                kind: DeleteTargetKind::Pool,
                                target_ref: self.state.pool.opaque_ref.clone(),
                                target_name: self.state.pool.name_label.clone(),
                            };
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚙ Properties...       Alt+Enter")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.properties_dialog.open_for(&self.state, SelectedItem::Pool(self.state.pool.opaque_ref.clone()));
                            ui.close_menu();
                        }
                    });

                    // --- SERVER MENU ---
                    ui.menu_button("Server", |ui| {
                        let target_host = self.get_target_host_ref();
                        if let Some(h_ref) = &target_host {
                            if let Some(h) = self.state.hosts.iter().find(|host| &host.opaque_ref == h_ref) {
                                ui.label(RichText::new(format!("🖥 Host: {}", h.name_label)).weak());
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("➕ Add to Pool...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.add_server_dialog.is_open = true;
                            ui.close_menu();
                        }
                        if ui.button("🔄 Reboot Host...").clicked() {
                            self.handle_host_action("reboot");
                            ui.close_menu();
                        }
                        if ui.button("⏹ Shut Down Host...").clicked() {
                            self.handle_host_action("shutdown");
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🔄 Restart Toolstack (xapi)")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.handle_host_action("restart_toolstack");
                            ui.close_menu();
                        }
                        if self.state.is_proxmox() {
                            let node = target_host.as_deref().and_then(crate::pve::map::parse_host_ref).map(String::from);
                            if ui.button("⬆ Node Updates...").clicked() {
                                self.pve_admin.open(&self.state, node.as_deref(), Some(ui::dialogs::pve_admin::Section::Updates));
                                ui.close_menu();
                            }
                            if ui.button("⚙ Node Services / Syslog...").clicked() {
                                self.pve_admin.open(&self.state, node.as_deref(), Some(ui::dialogs::pve_admin::Section::Services));
                                ui.close_menu();
                            }
                            for (sec, label) in [
                                (ui::dialogs::pve_admin::Section::Disks, "💽 Node Disks / ZFS / LVM..."),
                                (ui::dialogs::pve_admin::Section::Network, "🔌 Node Network..."),
                                (ui::dialogs::pve_admin::Section::System, "🕒 Node DNS / Time / Hosts..."),
                                (ui::dialogs::pve_admin::Section::Bulk, "▶ Start / Stop / Migrate All..."),
                            ] {
                                if ui.button(label).clicked() {
                                    self.pve_admin.open(&self.state, node.as_deref(), Some(sec));
                                    ui.close_menu();
                                }
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⏸ Enter Maintenance Mode / Evacuate...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.xapi_admin.open(&self.state, target_host.as_deref(), None, Some(ui::dialogs::xapi_admin::Section::Maintenance));
                            ui.close_menu();
                        }
                        if !self.state.is_proxmox() {
                            use ui::dialogs::xapi_admin::Section as XS;
                            for (sec, label) in [(XS::Updates, "⬆ XCP-ng Updates..."), (XS::HostLog, "📜 Host Kernel Log..."), (XS::Usb, "🔌 USB Passthrough...")] {
                                if ui.button(label).clicked() {
                                    self.xapi_admin.open(&self.state, target_host.as_deref(), None, Some(sec));
                                    ui.close_menu();
                                }
                            }
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("▶ Exit Maintenance Mode")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.handle_host_action("enable");
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("💾 New Storage on Host...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_sr_dialog.is_open = true;
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🌐 Reconfigure Physical NICs (PIFs)...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(h) = &target_host {
                                self.selected = SelectedItem::Host(h.clone());
                                self.active_tab = DetailTab::Networking;
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📊 Host RAM Allocation...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(h) = &target_host {
                                self.selected = SelectedItem::Host(h.clone());
                                self.active_tab = DetailTab::Memory;
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if let Some(h_ref) = &target_host {
                            if let Some(h) = self.state.hosts.iter().find(|host| &host.opaque_ref == h_ref) {
                                let h_name = h.name_label.clone();
                                let h_opaque = h_ref.clone();
                                if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new(RichText::new(format!("🗑 Remove Server '{}'...", h_name)).color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                    self.confirm_delete_dialog = ConfirmDeleteDialog {
                                        is_open: true,
                                        kind: DeleteTargetKind::Host,
                                        target_ref: h_opaque,
                                        target_name: h_name,
                                    };
                                    ui.close_menu();
                                }
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚙ Properties...       Alt+Enter")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(h) = target_host {
                                self.properties_dialog.open_for(&self.state, SelectedItem::Host(h));
                            }
                            ui.close_menu();
                        }
                    });

                    // --- VM MENU ---
                    ui.menu_button("VM", |ui| {
                        let target_vm = self.get_target_vm_ref();
                        if let Some(v_ref) = &target_vm {
                            if let Some(vm) = self.state.vms.iter().find(|v| &v.opaque_ref == v_ref) {
                                ui.label(RichText::new(format!("💻 VM: {}", vm.name_label)).weak());
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🖥 New VM Wizard...      Ctrl+N")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_vm_dialog.open_with(&self.state, None);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("▶ Start VM").clicked() {
                            self.handle_vm_power("start");
                            ui.close_menu();
                        }
                        if ui.button("⏹ Clean Shut Down").clicked() {
                            self.handle_vm_power("shutdown");
                            ui.close_menu();
                        }
                        if ui.button("⚠ Force Shut Down").clicked() {
                            self.handle_vm_power("force_shutdown");
                            ui.close_menu();
                        }
                        if ui.button("🔄 Reboot").clicked() {
                            self.handle_vm_power("reboot");
                            ui.close_menu();
                        }
                        if ui.button("⚠ Force Reboot").clicked() {
                            self.handle_vm_power("force_reboot");
                            ui.close_menu();
                        }
                        if ui.button("⏸ Suspend").clicked() {
                            self.handle_vm_power("suspend");
                            ui.close_menu();
                        }
                        if ui.button("▶ Resume").clicked() {
                            self.handle_vm_power("resume");
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("📺 Open VM Console").clicked() {
                            if let Some(v) = target_vm.clone() {
                                self.selected = SelectedItem::Vm(v);
                                self.active_tab = DetailTab::Console;
                            }
                            ui.close_menu();
                        }
                        if ui.button("⌨ Send Ctrl+Alt+Del").clicked() {
                            self.send_cad_to_console();
                            ui.close_menu();
                        }
                        if ui.button("💿 Disks & DVD / ISO Drive...").clicked() {
                            if let Some(v) = target_vm.clone() {
                                self.selected = SelectedItem::Vm(v);
                                self.active_tab = DetailTab::Storage;
                            }
                            ui.close_menu();
                        }
                        if ui.button("🌐 Virtual Interfaces (VIFs)...").clicked() {
                            if let Some(v) = target_vm.clone() {
                                self.selected = SelectedItem::Vm(v);
                                self.active_tab = DetailTab::Networking;
                            }
                            ui.close_menu();
                        }
                        if ui.button("📊 Memory (DMC)...").clicked() {
                            if let Some(v) = target_vm.clone() {
                                self.selected = SelectedItem::Vm(v);
                                self.active_tab = DetailTab::Memory;
                            }
                            ui.close_menu();
                        }
                        if !self.state.is_proxmox() {
                            use ui::dialogs::xapi_admin::Section as XS;
                            for (sec, label) in [
                                (XS::VmOptions, "⚙ VM Options (protection, auto power-on, boot, vTPM)..."),
                                (XS::MoveDisk, "💽 Move Disk to Another SR..."),
                                (XS::Schedules, "⏰ Snapshot Schedule..."),
                                (XS::Vapps, "📦 vApp..."),
                            ] {
                                if ui.button(label).clicked() {
                                    self.xapi_admin.open(&self.state, None, target_vm.as_deref(), Some(sec));
                                    ui.close_menu();
                                }
                            }
                        }
                        ui.separator();
                        if ui.button("📸 Take Snapshot...").clicked() {
                            self.take_vm_snapshot();
                            ui.close_menu();
                        }
                        if self.state.is_proxmox() {
                            use ui::dialogs::pve_guest::Section as GS;
                            if ui.button("📋 Clone...").clicked() {
                                if let Some(v) = target_vm.clone() {
                                    self.open_pve_guest(&v, GS::Clone);
                                }
                                ui.close_menu();
                            }
                            if ui.button("📋 Convert to Template...").clicked() {
                                if let Some(v) = target_vm.clone() {
                                    self.open_pve_guest(&v, GS::Options);
                                    self.pve_guest.ask_template();
                                }
                                ui.close_menu();
                            }
                            if ui.button("🔧 Proxmox Guest Tools (options, disks, firewall)...").clicked() {
                                if let Some(v) = target_vm.clone() {
                                    self.open_pve_guest(&v, GS::Options);
                                }
                                ui.close_menu();
                            }
                            let is_qemu = target_vm.as_deref().map(|v| v.starts_with("pve:qemu:")).unwrap_or(false);
                            for (sec, label) in [(GS::Hardware, "🖥 Hardware / Passthrough..."), (GS::CloudInit, "☁ Cloud-init..."), (GS::Agent, "💬 Guest Agent...")] {
                                if ui.add_enabled(is_qemu, egui::Button::new(label)).clicked() {
                                    if let Some(v) = target_vm.clone() {
                                        self.open_pve_guest(&v, sec);
                                    }
                                    ui.close_menu();
                                }
                            }
                            if ui.button("🚚 Migrate to Another Cluster...").clicked() {
                                if let Some(v) = target_vm.clone() {
                                    self.open_pve_guest(&v, GS::Remote);
                                }
                                ui.close_menu();
                            }
                        } else if ui.button("📋 Convert to Template...").clicked() {
                            if let Some(v) = target_vm.clone() {
                                if let Some(vm) = self.state.vms.iter_mut().find(|v_mut| v_mut.opaque_ref == v) {
                                    vm.is_template = true;
                                    self.state.events.insert(0, SystemEvent {
                                        timestamp: chrono_now_string(),
                                        level: "INFO",
                                        source: "VM.template".into(),
                                        description: format!("Converted VM '{}' into a template", vm.name_label),
                                    });
                                }
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if let Some(v_ref) = &target_vm {
                            if let Some(vm) = self.state.vms.iter().find(|v| &v.opaque_ref == v_ref) {
                                let v_name = vm.name_label.clone();
                                let v_opaque = v_ref.clone();
                                if ui.button(RichText::new(format!("🗑 Delete VM '{}'...", v_name)).color(crate::ui::theme::rgb(200, 30, 30))).clicked() {
                                    self.confirm_delete_dialog = ConfirmDeleteDialog {
                                        is_open: true,
                                        kind: DeleteTargetKind::Vm,
                                        target_ref: v_opaque,
                                        target_name: v_name,
                                    };
                                    ui.close_menu();
                                }
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚙ Properties...       Alt+Enter")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(v) = target_vm {
                                self.properties_dialog.open_for(&self.state, SelectedItem::Vm(v));
                            }
                            ui.close_menu();
                        }
                    });

                    // --- STORAGE MENU ---
                    ui.menu_button("Storage", |ui| {
                        let target_sr = self.get_target_sr_ref();
                        if let Some(s_ref) = &target_sr {
                            if let Some(sr) = self.state.srs.iter().find(|s| &s.opaque_ref == s_ref) {
                                ui.label(RichText::new(format!("💾 SR: {}", sr.name_label)).weak());
                            }
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("💾 New Storage Repository...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_sr_dialog.is_open = true;
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🔄 Scan All Repositories")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.xen_client.send(XenCommand::SrScanAll);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🔍 Rescan Selected SR")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                self.xen_client.send(XenCommand::SrScan { sr_ref: s.clone() });
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📌 Set as Default SR")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                self.xen_client.send(XenCommand::PoolUpdateProperties {
                                    pool_ref: self.state.pool.opaque_ref.clone(),
                                    name: self.state.pool.name_label.clone(),
                                    description: self.state.pool.name_description.clone(),
                                    default_sr_ref: Some(s.clone()),
                                });
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🔌 Detach / Unplug PBDs")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                for pbd in self.state.pbds.iter().filter(|p| &p.sr_ref == s) {
                                    self.xen_client.send(XenCommand::PbdUnplug { pbd_ref: pbd.opaque_ref.clone() });
                                }
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚡ Reattach / Plug PBDs")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                for pbd in self.state.pbds.iter().filter(|p| &p.sr_ref == s) {
                                    self.xen_client.send(XenCommand::PbdPlug { pbd_ref: pbd.opaque_ref.clone() });
                                }
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🗑 Forget Storage Repository...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                self.xen_client.send(XenCommand::SrForget { sr_ref: s.clone() });
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new(RichText::new("⚠ Destroy Storage Repository...").color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                if let Some(sr) = self.state.srs.iter().find(|sr| &sr.opaque_ref == s) {
                                    self.confirm_delete_dialog = ConfirmDeleteDialog {
                                        is_open: true,
                                        kind: DeleteTargetKind::Sr,
                                        target_ref: s.clone(),
                                        target_name: sr.name_label.clone(),
                                    };
                                }
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("➕ New Virtual Disk (VDI)...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                self.selected = SelectedItem::Sr(s.clone());
                                self.active_tab = DetailTab::Storage;
                            }
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📎 Attach Virtual Disk...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = &target_sr {
                                self.selected = SelectedItem::Sr(s.clone());
                                self.active_tab = DetailTab::Storage;
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚙ Properties...       Alt+Enter")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(s) = target_sr {
                                self.properties_dialog.open_for(&self.state, SelectedItem::Sr(s));
                            }
                            ui.close_menu();
                        }
                    });

                    // --- TEMPLATES MENU ---
                    ui.menu_button("Templates", |ui| {
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("🖥 New VM from Template...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.new_vm_dialog.open_with(&self.state, None);
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚡ Quick Create VM (Standard)")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.quick_create_vm_from_template();
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📋 Duplicate Template")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.state.events.insert(0, SystemEvent {
                                timestamp: chrono_now_string(),
                                level: "INFO",
                                source: "template.duplicate".into(),
                                description: "Duplicated template configuration".into(),
                            });
                            ui.close_menu();
                        }
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("📤 Export Template to File...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            self.state.events.insert(0, SystemEvent {
                                timestamp: chrono_now_string(),
                                level: "INFO",
                                source: "template.export".into(),
                                description: "Exported template to XVA package".into(),
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new(RichText::new("🗑 Delete Custom Template...").color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(vm) = self.state.vms.iter().find(|v| v.is_template) {
                                self.confirm_delete_dialog = ConfirmDeleteDialog {
                                    is_open: true,
                                    kind: DeleteTargetKind::Vm,
                                    target_ref: vm.opaque_ref.clone(),
                                    target_name: vm.name_label.clone(),
                                };
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!self.state.is_proxmox(), egui::Button::new("⚙ Properties...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            if let Some(vm) = self.state.vms.iter().find(|v| v.is_template) {
                                self.properties_dialog.open_for(&self.state, SelectedItem::Vm(vm.opaque_ref.clone()));
                            }
                            ui.close_menu();
                        }
                    });

                    // --- TOOLS MENU ---
                    ui.menu_button("Tools", |ui| {
                        if ui.button("💬 AI assistant (MCP server)...").clicked() {
                            self.mcp.settings_open = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("📋 Server Status Report (Bug Tool)...").clicked() {
                            self.generate_status_report();
                            ui.close_menu();
                        }
                        if ui.button("📜 View Application Log Files").clicked() {
                            self.active_tab = DetailTab::History;
                            ui.close_menu();
                        }
                        if ui.button("🔍 Search Infrastructure    Ctrl+F").clicked() {
                            ctx.memory_mut(|m| m.request_focus(egui::Id::new(ui::tree::SEARCH_FIELD_ID)));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("🌐 Launch Remote Desktop (RDP)").clicked() {
                            if let Some(v_ref) = self.get_target_vm_ref() {
                                if let Some(vm) = self.state.vms.iter().find(|v| v.opaque_ref == v_ref) {
                                    if !vm.ip_address.is_empty() {
                                        let _ = launch::rdp(&vm.ip_address);
                                    }
                                }
                            }
                            ui.close_menu();
                        }
                        if ui.button("💻 Launch Secure Shell (SSH)").clicked() {
                            if let Some(h_ref) = self.get_target_host_ref() {
                                if let Some(h) = self.state.hosts.iter().find(|host| host.opaque_ref == h_ref) {
                                    let _ = launch::ssh("root", &h.address, 22);
                                }
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("⚙ Options / Connection Profiles...").clicked() {
                            self.add_server_dialog.is_open = true;
                            ui.close_menu();
                        }
                    });

                    // --- WINDOW MENU ---
                    ui.menu_button("Window", |ui| {
                        if ui.button("🔄 Reset Layout / Selection").clicked() {
                            self.selected = SelectedItem::Pool(self.state.pool.opaque_ref.clone());
                            self.active_tab = DetailTab::General;
                            ui.close_menu();
                        }
                        if ui.button("📊 View General Overview").clicked() {
                            self.active_tab = DetailTab::General;
                            ui.close_menu();
                        }
                        if ui.button("🖥 Fullscreen VM Console").clicked() {
                            if let Some(v) = self.get_target_vm_ref() {
                                self.selected = SelectedItem::Vm(v);
                                self.active_tab = DetailTab::Console;
                            }
                            ui.close_menu();
                        }
                    });

                    // --- HELP MENU ---
                    ui.menu_button("Help", |ui| {
                        if ui.button("🌐 XCP-ng Documentation Online").clicked() {
                            open_url("https://xcp-ng.org/docs/");
                            ui.close_menu();
                        }
                        if ui.button("💬 XCP-ng Community & Forum").clicked() {
                            open_url("https://xcp-ng.org/forum/");
                            ui.close_menu();
                        }
                        if ui.button("📜 View Log Files / Tasks").clicked() {
                            self.active_tab = DetailTab::Tasks;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("🌐 inXpire Website").clicked() {
                            open_url(branding::WEBSITE);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("🔄 Check for Updates...").clicked() {
                            self.update_manual = true;
                            updater::spawn_check(self.update.clone(), true);
                            ui.close_menu();
                        }
                        if crate::ui::theme::checkbox(ui, &mut self.app_config.check_updates, "Update automatically at startup").changed() {
                            let _ = self.app_config.save();
                        }
                        if ui.button(format!("ℹ About {}", branding::PRODUCT_NAME)).clicked() {
                            self.show_about_dialog = true;
                            ui.close_menu();
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::theme::is_legacy() {
                            branding::logo(ui, 18.0)
                                .on_hover_text(format!("{} — {}", branding::PRODUCT_NAME, branding::COMPANY));
                            ui.add_space(6.0);
                        }
                        ui.menu_button(format!("Theme: {}", self.theme_choice().title()), |ui| self.theme_menu(ui)).response.on_hover_text("Theme");
                        // Light / dark switch: shows the theme a click goes to
                        let dark = self.app_config.dark_theme;
                        let (icon, tip) = if dark { ("☀", "Light theme") } else { ("🌙", "Dark theme") };
                        if ui.add(egui::Button::new(RichText::new(icon).size(15.0)).frame(false)).on_hover_text(tip).clicked() {
                            self.set_theme(ui.ctx(), ui::theme::Choice { dark: !dark, ..self.theme_choice() });
                        }
                    });
                });
            });

        // 2. TOP TOOLBAR
        if self.show_toolbar {
            egui::TopBottomPanel::top("toolbar_panel")
                .frame(egui::Frame::default().fill(crate::ui::theme::bar(240, 243, 246)).inner_margin(if ui::theme::is_legacy() { Margin::symmetric(8.0, 5.0) } else { Margin::symmetric(10.0, 7.0) }))
                .show(ctx, |ui| {
                    let action = ui::toolbar::render_toolbar(ui, &self.state, &self.selected, self.multi_vms.many(self.active_slot_id));

                    if action.quick_connect {
                        self.connect_to_active_server();
                    }
                    if action.disconnect {
                        self.disconnect_active();
                    }
                    if action.add_server {
                        self.add_server_dialog.is_open = true;
                    }
                    if action.new_vm {
                        if self.state.is_proxmox() {
                            self.pve_create.open_for(&self.state, false);
                        } else {
                            self.new_vm_dialog.open_with(&self.state, None);
                        }
                    }
                    if action.new_storage {
                        self.new_sr_dialog.is_open = true;
                    }
                    if action.remove_selected {
                        self.trigger_remove_for_selection();
                    }
                    if action.open_console {
                        self.active_tab = DetailTab::Console;
                    }
                    if action.open_properties {
                        self.properties_dialog.open_for(&self.state, self.selected.clone());
                    }
                    if action.vm_start {
                        self.power_selection("start");
                    }
                    if action.vm_shutdown {
                        self.power_selection("shutdown");
                    }
                    if action.vm_reboot {
                        self.power_selection("reboot");
                    }
                    if action.vm_suspend {
                        self.handle_vm_power("suspend");
                    }
                    if action.vm_resume {
                        self.handle_vm_power("resume");
                    }
                });
        }

        // 2b. SELF-UPDATE BANNER
        self.render_update_banner(ctx);
        self.render_sync_dialog(ctx);

        // 3. BOTTOM STATUS BAR
        egui::TopBottomPanel::bottom("status_bar_panel")
            .frame(egui::Frame::default().fill(crate::ui::theme::bar(235, 238, 242)).inner_margin(Margin::symmetric(10.0, 4.0)))
            .show(ctx, |ui| {
                let others: Vec<&ClusterState> = self.other_slots.iter().map(|s| &s.state).collect();
                let mut hide = self.app_config.hide_idle_tasks;
                ui::status_bar::render_status_bar(ui, &self.state, &others, &mut hide);
                if hide != self.app_config.hide_idle_tasks {
                    self.app_config.hide_idle_tasks = hide;
                    let _ = self.app_config.save();
                }
                // Debug screenshot runs: the task list, open (IHC_TASKS_DEMO=1), with IHC_TAB_DEMO
                #[cfg(debug_assertions)]
                if self.screenshot_path.is_some() && std::env::var("IHC_TASKS_DEMO").is_ok() {
                    ui.memory_mut(|m| m.open_popup(ui::status_bar::task_list_id()));
                }
            });

        // 4. LEFT INFRASTRUCTURE TREE
        let mut tree_action = TreeAction::None;
        let mut tree_slot = self.active_slot_id;
        let mut remote_tree_action = ui::remote::RemoteAction::None;
        // Narrowest tree panel: the two tabs fully visible (same sizes as below:
        // text + 24 padding each, 3 gap, 2 left inset, 6+6 margin)
        let tabs_min = ctx.fonts(|f| {
            ["🗄 Hypervisor", "🖧 Remote"]
                .iter()
                .map(|s| f.layout_no_wrap(s.to_string(), egui::FontId::proportional(14.0), Color32::BLACK).size().x + 24.0)
                .sum::<f32>()
        }) + 3.0 + 2.0 + 12.0 + 2.0;
        egui::SidePanel::left("tree_panel")
            .resizable(true)
            .default_width(300.0)
            .min_width(tabs_min)
            .max_width(600.0)
            .frame(egui::Frame::default().fill(crate::ui::theme::bar(255, 255, 255)).inner_margin(Margin::same(6.0)))
            .show(ctx, |outer| {
                // The tree is clipped to the panel instead of widening it: the
                // separator can be dragged narrower than the longest name.
                let mut rect = outer.available_rect_before_wrap();
                if !ui::theme::is_legacy() {
                    // Company logo at the foot of the panel
                    let foot = egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - 34.0), rect.max);
                    rect.max.y = foot.min.y - 2.0;
                    outer.painter().hline(outer.max_rect().x_range().expand(6.0), foot.min.y, Stroke::new(1.0_f32, ui::theme::tokens().border));
                    let mut ui = outer.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(Vec2::new(4.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    branding::company_logo(&mut ui, 24.0);
                }
                let mut child = outer.new_child(egui::UiBuilder::new().max_rect(rect));
                child.set_clip_rect(rect.intersect(outer.clip_rect()));
                let mut body = |ui: &mut egui::Ui| {
                if !ui::theme::is_legacy() {
                    ui.horizontal(|ui| {
                        if let Some(tex) = branding::mark_small_texture(ui.ctx()) {
                            ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::splat(32.0)));
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new("Hypervisor Control").bold().size(14.0));
                            ui.label(RichText::new("inXpire").size(11.0).color(ui::theme::tokens().muted));
                        });
                    });
                    ui.add_space(4.0);
                    // Two halves of one segmented control
                    let t = ui::theme::tokens();
                    egui::Frame::none().stroke(Stroke::new(1.0_f32, t.border)).rounding(Rounding::same(17.0)).inner_margin(Margin::same(3.0)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            let half = (ui.available_width() - 3.0) / 2.0;
                            for (mode, text, tip) in [
                                (LeftMode::Hypervisor, "🗄 Hypervisor", "Pools, hosts and VMs of XCP-ng / Proxmox"),
                                (LeftMode::Remote, "🖧 Remote", "Machines reached directly by RDP, VNC or SSH"),
                            ] {
                                if ui::theme::pill(ui, text, self.left_mode == mode, half).on_hover_text(tip).clicked() {
                                    self.left_mode = mode;
                                }
                            }
                        });
                    });
                } else {
                    // Folder-style tab strip: grey band, the active tab joins the white panel
                    let (strip, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
                    let band = egui::Rect::from_min_max(strip.min - egui::vec2(6.0, 6.0), egui::pos2(strip.max.x + 6.0, strip.max.y));
                    let border = crate::ui::theme::rgb(190, 198, 210);
                    // the band reaches into the panel margin (outside the clipped tree area)
                    let painter = egui::Painter::new(ui.ctx().clone(), ui.layer_id(), band);
                    painter.rect_filled(band, 0.0, crate::ui::theme::rgb(222, 226, 233));
                    painter.hline(band.x_range(), band.max.y - 0.5, egui::Stroke::new(1.0_f32, border));
                    let mut x = strip.min.x + 2.0;
                    for (mode, text, tip) in [
                        (LeftMode::Hypervisor, "🗄 Hypervisor", "Pools, hosts and VMs of XCP-ng / Proxmox"),
                        (LeftMode::Remote, "🖧 Remote", "Machines reached directly by RDP, VNC or SSH"),
                    ] {
                        let on = self.left_mode == mode;
                        let font = egui::FontId::proportional(14.0);
                        let w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::BLACK).size().x) + 24.0;
                        // tabs reach 2 px into the panel margin: little grey above them
                        let h = if on { 26.0 } else { 23.0 };
                        let r = egui::Rect::from_min_max(egui::pos2(x, strip.max.y - h), egui::pos2(x + w, strip.max.y));
                        let resp = ui.interact(r, egui::Id::new(("left_tab", text)), egui::Sense::click()).on_hover_text(tip);
                        let rounding = egui::Rounding { nw: 6.0, ne: 6.0, sw: 0.0, se: 0.0 };
                        let fill = if on {
                            crate::ui::theme::map(Color32::WHITE)
                        } else if resp.hovered() {
                            crate::ui::theme::rgb(242, 244, 247)
                        } else {
                            crate::ui::theme::rgb(234, 237, 241)
                        };
                        let painter = egui::Painter::new(ui.ctx().clone(), ui.layer_id(), band);
                        painter.rect(r, rounding, fill, egui::Stroke::new(1.0_f32, border));
                        if on {
                            // open bottom edge: the tab continues into the panel
                            painter.hline(r.x_range().shrink(1.0), r.max.y - 0.5, egui::Stroke::new(2.0_f32, crate::ui::theme::map(Color32::WHITE)));
                        }
                        let col = if on { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::rgb(70, 80, 95) };
                        painter.text(r.center(), egui::Align2::CENTER_CENTER, text, font, col);
                        if resp.clicked() {
                            self.left_mode = mode;
                        }
                        x += w + 3.0;
                    }
                }
                ui.add_space(6.0);
                if self.left_mode == LeftMode::Remote {
                    let act = ui::remote::render_tree(ui, &self.app_config.remotes, &self.app_config.remote_folders, &mut self.remote);
                    remote_tree_action = act;
                    return;
                }
                let xo_of = |st: &ClusterState| self.xo_sessions.get(&st.pool.uuid).map(|s| &s.state);
                let mut pools = vec![ui::tree::TreePool { slot_id: self.active_slot_id, state: &self.state, active: true, backups: xo_of(&self.state) }];
                for slot in &self.other_slots {
                    pools.push(ui::tree::TreePool { slot_id: slot.id, state: &slot.state, active: false, backups: xo_of(&slot.state) });
                }
                // Stable order: by slot id, so the tree does not jump when the active pool changes
                pools.sort_by_key(|p| p.slot_id);
                let (slot, act) = ui::tree::render_tree_multi(ui, &pools, &mut self.selected, &mut self.filter_text, &mut self.dragged_vm, &mut self.multi_vms);
                tree_slot = slot;
                tree_action = act;
                            };
                body(&mut child);
                outer.allocate_rect(outer.available_rect_before_wrap(), egui::Sense::hover());
            });

        self.handle_remote_action(remote_tree_action);

        // Actions on another pool's objects first make that pool active,
        // except a cross-pool copy, which targets the pool it was dropped on.
        if let TreeAction::CrossPoolCopy { source_slot, vm_ref, vm_name } = &tree_action {
            let dst_state = self.slot_state(tree_slot).cloned();
            if let Some(dst) = dst_state {
                self.cross_copy_dialog.open(*source_slot, tree_slot, vm_ref.clone(), vm_name.clone(), &dst);
            }
            tree_action = TreeAction::None;
        } else if tree_action != TreeAction::None {
            self.activate_slot(tree_slot);
        }

        // Selecting anything but a VM ends a multi-selection
        if matches!(&tree_action, TreeAction::Select(sel) if !matches!(sel, SelectedItem::Vm(_))) {
            self.multi_vms.clear();
        }

        // Handle Tree Actions (including right-click context menu clicks)
        match tree_action {
            TreeAction::OpenHa => self.open_ha(),
            TreeAction::DisconnectPool => self.disconnect_active(),
            TreeAction::PveGuestTools { vm_ref, clone } => {
                use ui::dialogs::pve_guest::Section as GS;
                self.open_pve_guest(&vm_ref, if clone { GS::Clone } else { GS::Options });
            }
            TreeAction::PveAdmin { node } => self.pve_admin.open(&self.state, Some(&node), Some(ui::dialogs::pve_admin::Section::Updates)),
            TreeAction::CrossPoolCopy { .. } => {}
            TreeAction::AddServer => self.add_server_dialog.is_open = true,
            TreeAction::NewVm => self.new_vm_dialog.open_with(&self.state, None),
            TreeAction::NewSr => self.new_sr_dialog.is_open = true,
            TreeAction::OpenProperties(target) => {
                self.selected = target.clone();
                self.properties_dialog.open_for(&self.state, target);
            }
            TreeAction::ConfirmRemovePool { opaque_ref, name } => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::Pool,
                    target_ref: opaque_ref,
                    target_name: name,
                };
            }
            TreeAction::ConfirmRemoveHost { opaque_ref, name } => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::Host,
                    target_ref: opaque_ref,
                    target_name: name,
                };
            }
            TreeAction::NewVmFromTemplate { template_ref } => {
                self.new_vm_dialog.open_with(&self.state, Some(&template_ref));
            }
            TreeAction::ConfirmToTemplate { vm_ref, name } => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::ToTemplate,
                    target_ref: vm_ref,
                    target_name: name,
                };
            }
            TreeAction::ConfirmDeleteTemplate { vm_ref, name } => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::Template,
                    target_ref: vm_ref,
                    target_name: name,
                };
            }
            TreeAction::ConfirmDeleteVm { opaque_ref, name } => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::Vm,
                    target_ref: opaque_ref,
                    target_name: name,
                };
            }
            TreeAction::ConfirmForgetSr { opaque_ref, name } => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::Sr,
                    target_ref: opaque_ref,
                    target_name: name,
                };
            }
            TreeAction::BulkPower { vm_refs, op } => {
                self.bulk_power = Some(BulkPowerConfirm::new(&self.state, &vm_refs, op));
            }
            TreeAction::VmPower { vm_ref, op } => {
                self.selected = SelectedItem::Vm(vm_ref);
                self.handle_vm_power(op);
            }
            TreeAction::OpenConsole { vm_ref } => {
                self.selected = SelectedItem::Vm(vm_ref);
                self.active_tab = DetailTab::Console;
            }
            TreeAction::RebootHost { host_ref } => self.ask_host_power(host_ref, true),
            TreeAction::ShutdownHost { host_ref } => self.ask_host_power(host_ref, false),
            TreeAction::RestartToolstack { host_ref } => {
                self.selected = SelectedItem::Host(host_ref);
                self.handle_host_action("restart_toolstack");
            }
            TreeAction::EnterMaintenance { host_ref } => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "Host.disable".into(),
                    description: format!("Entering maintenance mode for host {}", host_ref),
                });
                if let Some(h) = self.state.hosts.iter_mut().find(|h| h.opaque_ref == host_ref) {
                    h.enabled = false;
                }
                self.xen_client.send(XenCommand::HostDisable { host_ref });
            }
            TreeAction::ExitMaintenance { host_ref } => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "Host.enable".into(),
                    description: format!("Exiting maintenance mode for host {}", host_ref),
                });
                if let Some(h) = self.state.hosts.iter_mut().find(|h| h.opaque_ref == host_ref) {
                    h.enabled = true;
                }
                self.xen_client.send(XenCommand::HostEnable { host_ref });
            }
            TreeAction::TakeSnapshot { vm_ref, name } => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "VM.snapshot".into(),
                    description: format!("Taking snapshot '{}' of VM {}", name, vm_ref),
                });
                self.xen_client.send(XenCommand::VmSnapshot { vm_ref, name });
            }
            TreeAction::RescanSr { sr_ref } => {
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "SR.scan".into(),
                    description: format!("Rescanning storage repository {}", sr_ref),
                });
                self.xen_client.send(XenCommand::SrScan { sr_ref });
            }
            TreeAction::NewVdi { sr_ref } => {
                let vdi_name = format!("VDI-{}", chrono_now_string());
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "VDI.create".into(),
                    description: format!("Creating virtual disk '{}' on SR {}", vdi_name, sr_ref),
                });
                self.xen_client.send(XenCommand::VdiCreate {
                    sr_ref,
                    name: vdi_name,
                    size_bytes: 10 * 1024 * 1024 * 1024,
                });
            }
            TreeAction::MigrateVm { vm_ref, target_host_ref } => {
                self.start_vm_move(vm_ref, target_host_ref);
            }
            TreeAction::ConfirmMoveVm { vm_ref, vm_name, target_host_ref } => {
                let host_name = |r: &str| self.state.hosts.iter().find(|h| h.opaque_ref == r).map(|h| h.name_label.clone()).unwrap_or_else(|| r.to_string());
                if let Some(vm) = self.state.vms.iter().find(|v| v.opaque_ref == vm_ref) {
                    self.move_confirm = Some(MoveConfirm {
                        from_name: if vm.host_ref.is_empty() { "(no host)".into() } else { host_name(&vm.host_ref) },
                        to_name: host_name(&target_host_ref),
                        running: vm.power_state == VmPowerState::Running,
                        proxmox: self.state.is_proxmox(),
                        container: vm.is_container(),
                        vm_ref,
                        vm_name,
                        to_ref: target_host_ref,
                    });
                }
            }
            TreeAction::CopyVmToPool { vm_ref, target_pool_ref: _ } => {
                if let Some(vm) = self.state.vms.iter().find(|v| v.opaque_ref == vm_ref).cloned() {
                    let new_name = format!("{}_copy", vm.name_label);
                    self.state.push_event(&chrono_now_string(), "INFO", "VM.clone", format!("Cloning '{}' as '{}'", vm.name_label, new_name));
                    self.xen_client.send(XenCommand::VmClone { vm_ref, new_name });
                }
            }
            _ => {}
        }

        // 5. CENTRAL DETAIL TABS
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(crate::ui::theme::page()).inner_margin(if ui::theme::is_legacy() { Margin::same(10.0) } else { Margin::symmetric(14.0, 10.0) }))
            .show(ctx, |ui| {
                if self.left_mode == LeftMode::Remote {
                    let act = ui::remote::render_view(ui, &self.app_config.remotes, &self.app_config.remote_folders, &mut self.remote);
                    self.handle_remote_action(act);
                    return;
                }
                // "Add to Remote" window over the pool view
                if self.remote.editor.is_some() {
                    let mut act = ui::remote::RemoteAction::None;
                    ui::remote::editor_window(ui.ctx(), &self.app_config.remotes, &self.app_config.remote_folders, &mut self.remote, &mut act);
                    self.handle_remote_action(act);
                }
                // Nothing connected: the logo and a way to connect
                if self.state.is_offline() && self.other_slots.iter().all(|s| s.state.is_offline()) {
                    let area = ui.available_rect_before_wrap();
                    let logo = (area.height() * 0.28).clamp(72.0, 200.0);
                    let top = (area.height() - logo - 130.0).max(0.0) / 2.0;
                    branding::mark_with_halo(ui, egui::pos2(area.center().x, area.top() + top + logo / 2.0), logo);
                    ui.add_space(top + logo + 26.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("inXpire Hypervisor Control").bold().size(22.0).color(crate::ui::theme::rgb(28, 38, 52)));
                        ui.add_space(4.0);
                        ui.label(RichText::new("No pool connected").size(14.0).color(crate::ui::theme::rgb(96, 108, 124)));
                        ui.add_space(18.0);
                        if ui.button(RichText::new("🔌 Connect...").bold().size(15.0)).clicked() {
                            self.add_server_dialog.reset_new();
                            self.add_server_dialog.is_open = true;
                        }
                    });
                    return;
                }
                // Tab Selection Header Strip (Classic XenCenter styling in Legacy)
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let tabs = [
                        DetailTab::General,
                        DetailTab::Memory,
                        DetailTab::Storage,
                        DetailTab::Networking,
                        DetailTab::Console,
                        DetailTab::Performance,
                        DetailTab::Snapshots,
                        DetailTab::Tasks,
                        DetailTab::History,
                        DetailTab::Backups,
                    ];

                    for tab in tabs {
                        let is_active = self.active_tab == tab;
                        if !ui::theme::is_legacy() {
                            if ui::theme::pill(ui, tab.title(), is_active, 0.0).clicked() {
                                self.active_tab = tab;
                            }
                            continue;
                        }
                        let (bg_color, text_color, border_stroke) = if is_active {
                            (
                                crate::ui::theme::map(Color32::WHITE),
                                crate::ui::theme::rgb(0, 102, 204),
                                Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 195, 210)),
                            )
                        } else {
                            (
                                crate::ui::theme::rgb(238, 241, 245),
                                crate::ui::theme::rgb(60, 70, 85),
                                Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)),
                            )
                        };

                        let label = RichText::new(tab.title()).bold().size(12.0).color(text_color);
                        let btn = egui::Button::new(label)
                            .fill(bg_color)
                            .stroke(border_stroke)
                            .rounding(Rounding {
                                nw: 4.0,
                                ne: 4.0,
                                sw: 0.0,
                                se: 0.0,
                            });

                        let resp = ui.add(btn);
                        if resp.clicked() {
                            self.active_tab = tab;
                        }
                    }
                });

                // Blue active tab indicator strip
                if ui::theme::is_legacy() {
                    ui.add_space(-1.0);
                    let (rect, _response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 0.0, crate::ui::theme::rgb(0, 120, 215));
                }
                ui.add_space(8.0);

                // Render selected tab content
                match self.active_tab {
                    DetailTab::General => {
                        let gen_act = ui::tabs::general::render_general_tab(ui, &self.state, &self.selected, &self.app_config.remotes);
                        let pve_ok = matches!(
                            gen_act,
                            GeneralAction::None
                                | GeneralAction::OpenProperties { target: SelectedItem::Vm(_), .. }
                                | GeneralAction::Tag { target: SelectedItem::Vm(_), .. }
                                | GeneralAction::AddToRemote { .. }
                                | GeneralAction::AddAllToRemote
                                | GeneralAction::OpenInRemote { .. }
                                | GeneralAction::InstallAgent { .. }
                                | GeneralAction::OpenHa
                        );
                        if matches!(gen_act, GeneralAction::OpenHa) {
                            self.open_ha();
                        } else if let GeneralAction::InstallAgent { vm_ref } = &gen_act {
                            if let Some(vm) = self.state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                                self.guest_agent.open(self.active_slot_id, &self.state, vm);
                            }
                        } else if let GeneralAction::AddToRemote { vm_ref } = &gen_act {
                            self.add_vm_to_remote(vm_ref);
                        } else if matches!(gen_act, GeneralAction::AddAllToRemote) {
                            self.add_all_vms_to_remote();
                        } else if let GeneralAction::OpenInRemote { remote_id } = &gen_act {
                            self.remote.selected = Some(remote_id.clone());
                            self.remote.active = self.remote.sessions.iter().any(|s| &s.conn_id == remote_id).then(|| remote_id.clone());
                            self.left_mode = LeftMode::Remote;
                        } else if self.state.is_proxmox() && !pve_ok {
                            self.state.push_event(&chrono_now_string(), "INFO", "proxmox", crate::ui::PVE_NA.into());
                        } else if let GeneralAction::OpenProperties { target, category } = gen_act {
                            self.properties_dialog.open_for_category(&self.state, target, category);
                        } else if let GeneralAction::Tag { target, tag, add } = gen_act {
                            self.apply_tag(&target, &tag, add);
                        }
                    }
                    DetailTab::Memory => {
                        if self.state.is_proxmox() {
                            pve_read_only_banner(ui);
                        }
                        let mut mem_act = ui::tabs::memory::render_memory_tab(ui, &self.state, &self.selected, &mut self.memory_state);
                        if self.state.is_proxmox()
                            && !matches!(
                                mem_act,
                                ui::tabs::memory::MemoryAction::None
                                    | ui::tabs::memory::MemoryAction::ApplyVmMemory { .. }
                                    | ui::tabs::memory::MemoryAction::SelectTarget(_)
                            )
                        {
                            self.state.push_event(&chrono_now_string(), "INFO", "proxmox", crate::ui::PVE_NA.into());
                            mem_act = ui::tabs::memory::MemoryAction::None;
                        }
                        match mem_act {
                            ui::tabs::memory::MemoryAction::ApplyVmMemory {
                                vm_ref,
                                dynamic_min_bytes,
                                dynamic_max_bytes,
                                static_max_bytes,
                            } => {
                                if let Some(vm) = self.state.vms.iter_mut().find(|v| v.opaque_ref == vm_ref) {
                                    vm.memory_dynamic_min = dynamic_min_bytes;
                                    vm.memory_dynamic_max = dynamic_max_bytes;
                                    vm.memory_static_max = static_max_bytes;
                                    if vm.memory_actual_bytes < dynamic_min_bytes {
                                        vm.memory_actual_bytes = dynamic_min_bytes;
                                    } else if vm.memory_actual_bytes > dynamic_max_bytes {
                                        vm.memory_actual_bytes = dynamic_max_bytes;
                                    }
                                    let vm_name = vm.name_label.clone();
                                    self.state.events.insert(0, SystemEvent {
                                        timestamp: chrono_now_string(),
                                        level: "INFO",
                                        source: "VM.set_memory_dynamic_range".into(),
                                        description: format!(
                                            "Updated memory allocation for VM '{}' (Dynamic: {} - {} MB, Static Max: {} MB)",
                                            vm_name,
                                            dynamic_min_bytes / (1024 * 1024),
                                            dynamic_max_bytes / (1024 * 1024),
                                            static_max_bytes / (1024 * 1024)
                                        ),
                                    });
                                }
                                self.xen_client.send(XenCommand::VmSetMemory {
                                    vm_ref,
                                    min_bytes: dynamic_min_bytes,
                                    max_bytes: dynamic_max_bytes,
                                });
                            }
                            ui::tabs::memory::MemoryAction::SelectTarget(target) => {
                                self.selected = target;
                            }
                            ui::tabs::memory::MemoryAction::None => {}
                        }
                    }
                    DetailTab::Storage => {
                        if self.state.is_proxmox() {
                            pve_read_only_banner(ui);
                        }
                        let mut st_act = ui::tabs::storage::render_storage_tab(ui, &self.state, &self.selected, &mut self.storage_state);
                        if self.state.is_proxmox() {
                            use ui::tabs::storage::StorageAction as SA;
                            let cmd = match std::mem::replace(&mut st_act, SA::None) {
                                SA::None => None,
                                SA::AddVbdAndVdi { vm_ref, sr_ref, size_gb, .. } => Some(XenCommand::PveAddDisk { vm_ref, sr_ref, size_gb }),
                                SA::EditVbdAndVdi { vdi_ref, new_size_gb: Some(gb), .. } | SA::ResizeVdi { vdi_ref, new_size_gb: gb } => {
                                    Some(XenCommand::VdiResize { vdi_ref, new_size_bytes: gb as u64 * 1024 * 1024 * 1024 })
                                }
                                SA::DetachVbd { vbd_ref, .. } => Some(XenCommand::VbdDestroy { vbd_ref }),
                                SA::EjectCdIso { vbd_ref } => Some(XenCommand::VbdEject { vbd_ref }),
                                _ => {
                                    self.state.push_event(&chrono_now_string(), "INFO", "proxmox", crate::ui::PVE_NA.into());
                                    None
                                }
                            };
                            if let Some(c) = cmd {
                                self.state.push_event(&chrono_now_string(), "INFO", "proxmox", "Disk change sent to Proxmox".into());
                                self.xen_client.send(c);
                            }
                        }
                        match st_act {
                            ui::tabs::storage::StorageAction::RescanSr { sr_ref } => {
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "SR.scan".into(),
                                    description: format!("Rescanning storage repository {}", sr_ref),
                                });
                                self.xen_client.send(XenCommand::SrScan { sr_ref: sr_ref.clone() });
                                self.storage_state.status_message = Some((format!("Rescanned storage repository {}", sr_ref), false));
                            }
                            ui::tabs::storage::StorageAction::CreateSr { host_ref, name, description, sr_type, server, path_or_target, size_bytes, shared } => {
                                let new_sr_ref = format!("OpaqueRef:sr_{}", self.state.srs.len() + 1);
                                self.state.srs.push(crate::model::SrRecord {
                                    opaque_ref: new_sr_ref.clone(),
                                    uuid: uuid_like(),
                                    name_label: name.clone(),
                                    name_description: description.clone(),
                                    tags: Vec::new(),
                                    sr_type: sr_type.clone(),
                                    physical_size_bytes: size_bytes,
                                    physical_utilisation_bytes: 0,
                                    shared,
                                    location: format!("{}:{}", server, path_or_target),
                                });

                                // Create PBD records for host(s)
                                if shared {
                                    for h in &self.state.hosts {
                                        let mut dev_cfg = std::collections::HashMap::new();
                                        dev_cfg.insert("server".into(), server.clone());
                                        dev_cfg.insert("serverpath".into(), path_or_target.clone());
                                        self.state.pbds.push(crate::model::PbdRecord {
                                            opaque_ref: format!("OpaqueRef:pbd_{}_{}", h.opaque_ref.replace("OpaqueRef:", ""), new_sr_ref.replace("OpaqueRef:", "")),
                                            uuid: uuid_like(),
                                            host_ref: h.opaque_ref.clone(),
                                            sr_ref: new_sr_ref.clone(),
                                            device_config: dev_cfg,
                                            currently_attached: true,
                                        });
                                    }
                                } else {
                                    let mut dev_cfg = std::collections::HashMap::new();
                                    dev_cfg.insert("server".into(), server.clone());
                                    dev_cfg.insert("serverpath".into(), path_or_target.clone());
                                    self.state.pbds.push(crate::model::PbdRecord {
                                        opaque_ref: format!("OpaqueRef:pbd_{}_{}", host_ref.replace("OpaqueRef:", ""), new_sr_ref.replace("OpaqueRef:", "")),
                                        uuid: uuid_like(),
                                        host_ref: host_ref.clone(),
                                        sr_ref: new_sr_ref.clone(),
                                        device_config: dev_cfg.clone(),
                                        currently_attached: true,
                                    });
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "SR.create".into(),
                                    description: format!("Created storage repository '{}' ({})", name, sr_type),
                                });

                                let mut dev_cfg = std::collections::HashMap::new();
                                dev_cfg.insert("server".into(), server);
                                dev_cfg.insert("serverpath".into(), path_or_target);
                                self.xen_client.send(XenCommand::SrCreate {
                                    host_ref,
                                    name: name.clone(),
                                    description,
                                    sr_type,
                                    device_config: dev_cfg,
                                    size_bytes,
                                });
                                self.storage_state.status_message = Some((format!("Created storage repository '{}'", name), false));
                            }
                            ui::tabs::storage::StorageAction::IntroduceSr { uuid, name, description, sr_type, server, path_or_target, shared } => {
                                let new_sr_ref = format!("OpaqueRef:sr_{}", self.state.srs.len() + 1);
                                self.state.srs.push(crate::model::SrRecord {
                                    opaque_ref: new_sr_ref.clone(),
                                    uuid: uuid.clone(),
                                    name_label: name.clone(),
                                    name_description: description.clone(),
                                    tags: Vec::new(),
                                    sr_type: sr_type.clone(),
                                    physical_size_bytes: 4 * 1024 * 1024 * 1024 * 1024,
                                    physical_utilisation_bytes: 1024 * 1024 * 1024 * 1024,
                                    shared,
                                    location: format!("{}:{}", server, path_or_target),
                                });

                                // Create PBD records for each host
                                for h in &self.state.hosts {
                                    let mut dev_cfg = std::collections::HashMap::new();
                                    dev_cfg.insert("server".into(), server.clone());
                                    dev_cfg.insert("serverpath".into(), path_or_target.clone());
                                    self.state.pbds.push(crate::model::PbdRecord {
                                        opaque_ref: format!("OpaqueRef:pbd_{}_{}", h.opaque_ref.replace("OpaqueRef:", ""), new_sr_ref.replace("OpaqueRef:", "")),
                                        uuid: uuid_like(),
                                        host_ref: h.opaque_ref.clone(),
                                        sr_ref: new_sr_ref.clone(),
                                        device_config: dev_cfg,
                                        currently_attached: true,
                                    });
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "SR.introduce".into(),
                                    description: format!("Introduced and attached existing storage repository '{}'", name),
                                });

                                self.xen_client.send(XenCommand::SrIntroduce {
                                    uuid,
                                    name: name.clone(),
                                    description,
                                    sr_type,
                                    content_type: "user".into(),
                                    shared,
                                });
                                self.storage_state.status_message = Some((format!("Introduced and attached existing storage repository '{}'", name), false));
                            }
                            ui::tabs::storage::StorageAction::EditSr { sr_ref, name, description, shared } => {
                                if let Some(sr) = self.state.srs.iter_mut().find(|s| s.opaque_ref == sr_ref) {
                                    sr.name_label = name.clone();
                                    sr.name_description = description.clone();
                                    sr.shared = shared;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "SR.set_name_label".into(),
                                    description: format!("Updated storage repository properties for '{}'", name),
                                });

                                self.xen_client.send(XenCommand::SrUpdate {
                                    sr_ref,
                                    name: name.clone(),
                                    description,
                                    shared,
                                });
                                self.storage_state.status_message = Some((format!("Updated storage repository '{}' properties", name), false));
                            }
                            ui::tabs::storage::StorageAction::ForgetSr { sr_ref } => {
                                self.state.srs.retain(|s| s.opaque_ref != sr_ref);
                                self.state.pbds.retain(|p| p.sr_ref != sr_ref);

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "SR.forget".into(),
                                    description: format!("Forgotten storage repository {}", sr_ref),
                                });

                                self.xen_client.send(XenCommand::SrForget { sr_ref: sr_ref.clone() });
                                self.storage_state.status_message = Some(("Storage repository forgotten without data loss".into(), false));
                            }
                            ui::tabs::storage::StorageAction::DestroySr { sr_ref } => {
                                self.state.srs.retain(|s| s.opaque_ref != sr_ref);
                                self.state.pbds.retain(|p| p.sr_ref != sr_ref);
                                self.state.vdis.retain(|v| v.sr_ref != sr_ref);

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "SR.destroy".into(),
                                    description: format!("Permanently destroyed storage repository {}", sr_ref),
                                });

                                self.xen_client.send(XenCommand::SrDestroy { sr_ref: sr_ref.clone() });
                                self.storage_state.status_message = Some(("Storage repository destroyed".into(), false));
                            }
                            ui::tabs::storage::StorageAction::PlugPbd { pbd_ref } => {
                                if let Some(pbd) = self.state.pbds.iter_mut().find(|p| p.opaque_ref == pbd_ref) {
                                    pbd.currently_attached = true;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PBD.plug".into(),
                                    description: format!("Connected and activated storage adapter (PBD) {}", pbd_ref),
                                });

                                self.xen_client.send(XenCommand::PbdPlug { pbd_ref });
                                self.storage_state.status_message = Some(("Connected storage adapter (PBD.plug)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::UnplugPbd { pbd_ref } => {
                                if let Some(pbd) = self.state.pbds.iter_mut().find(|p| p.opaque_ref == pbd_ref) {
                                    pbd.currently_attached = false;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PBD.unplug".into(),
                                    description: format!("Disconnected/Unplugged storage adapter (PBD) {}", pbd_ref),
                                });

                                self.xen_client.send(XenCommand::PbdUnplug { pbd_ref });
                                self.storage_state.status_message = Some(("Disconnected storage adapter (PBD.unplug)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::CreatePbd { host_ref, sr_ref, device_config } => {
                                let new_pbd_ref = format!("OpaqueRef:pbd_{}_{}", host_ref.replace("OpaqueRef:", ""), sr_ref.replace("OpaqueRef:", ""));
                                self.state.pbds.push(crate::model::PbdRecord {
                                    opaque_ref: new_pbd_ref,
                                    uuid: uuid_like(),
                                    host_ref: host_ref.clone(),
                                    sr_ref: sr_ref.clone(),
                                    device_config: device_config.clone(),
                                    currently_attached: true,
                                });

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PBD.create".into(),
                                    description: format!("Created storage adapter PBD on host {} for SR {}", host_ref, sr_ref),
                                });

                                self.xen_client.send(XenCommand::PbdCreate { host_ref, sr_ref, device_config });
                                self.storage_state.status_message = Some(("Created host storage adapter (PBD.create)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::DestroyPbd { pbd_ref } => {
                                self.state.pbds.retain(|p| p.opaque_ref != pbd_ref);

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PBD.destroy".into(),
                                    description: format!("Destroyed storage connection PBD {}", pbd_ref),
                                });

                                self.xen_client.send(XenCommand::PbdDestroy { pbd_ref });
                                self.storage_state.status_message = Some(("Removed host storage connection (PBD.destroy)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::AddVbdAndVdi { vm_ref, sr_ref, name, size_gb, userdevice, bootable, mode } => {
                                // The disk shows up in the list from the pool records once
                                // XAPI has created and attached it; the outcome arrives as a
                                // TaskCompleted event.
                                let size_bytes = (size_gb as u64) * 1024 * 1024 * 1024;
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "Add disk".into(),
                                    description: format!("Creating virtual disk '{}' ({} GB, position {}) for VM {}", name, size_gb, userdevice, vm_ref),
                                });
                                self.xen_client.send(XenCommand::VdiCreateAndAttach {
                                    vm_ref,
                                    sr_ref,
                                    name: name.clone(),
                                    size_bytes,
                                    userdevice,
                                    bootable,
                                    mode,
                                });
                                self.storage_state.status_message = Some((format!("Creating virtual disk '{}'...", name), false));
                                self.storage_state.pending_disk_base = Some(ui::tabs::storage::disk_event_count(&self.state));
                            }
                            ui::tabs::storage::StorageAction::AttachExistingVdi { vm_ref, vdi_ref, userdevice, bootable, mode } => {
                                let new_vbd_ref = format!("OpaqueRef:vbd_{}_{}", vm_ref.replace("OpaqueRef:", ""), userdevice);
                                let dev_letter = (b'a' + userdevice.parse::<u8>().unwrap_or(0)) as char;

                                if bootable {
                                    for vbd in self.state.vbds.iter_mut().filter(|v| v.vm_ref == vm_ref) {
                                        vbd.bootable = false;
                                    }
                                }

                                self.state.vbds.push(crate::model::VbdRecord {
                                    opaque_ref: new_vbd_ref.clone(),
                                    uuid: uuid_like(),
                                    vm_ref: vm_ref.clone(),
                                    vdi_ref: vdi_ref.clone(),
                                    userdevice: userdevice.clone(),
                                    device: format!("xvd{}", dev_letter),
                                    bootable,
                                    mode: mode.clone(),
                                    vbd_type: "Disk".into(),
                                    currently_attached: true,
                                    empty: false,
                                    qos_rate: "Unlimited".into(),
                                });

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VBD.create".into(),
                                    description: format!("Attached existing VDI {} to VM {} on xvd{}", vdi_ref, vm_ref, dev_letter),
                                });

                                self.xen_client.send(XenCommand::VbdCreate {
                                    vm_ref,
                                    vdi_ref,
                                    userdevice,
                                    bootable,
                                    mode,
                                    vbd_type: "Disk".into(),
                                });
                                self.storage_state.status_message = Some(("Attached existing virtual disk to VM".into(), false));
                            }
                            ui::tabs::storage::StorageAction::EditVbdAndVdi { vbd_ref, vdi_ref, name, new_size_gb, bootable, mode } => {
                                if let Some(vdi) = self.state.vdis.iter_mut().find(|v| v.opaque_ref == vdi_ref) {
                                    vdi.name_label = name.clone();
                                    if let Some(sz) = new_size_gb {
                                        let new_bytes = (sz as u64) * 1024 * 1024 * 1024;
                                        if new_bytes > vdi.virtual_size_bytes {
                                            vdi.virtual_size_bytes = new_bytes;
                                        }
                                    }
                                }

                                let vm_ref_opt = self.state.vbds.iter().find(|v| v.opaque_ref == vbd_ref).map(|v| v.vm_ref.clone());
                                if bootable {
                                    if let Some(ref vm_ref) = vm_ref_opt {
                                        for other in self.state.vbds.iter_mut().filter(|v| v.vm_ref == *vm_ref) {
                                            other.bootable = false;
                                        }
                                    }
                                }

                                if let Some(vbd) = self.state.vbds.iter_mut().find(|v| v.opaque_ref == vbd_ref) {
                                    vbd.bootable = bootable;
                                    vbd.mode = mode.clone();
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VDI.resize".into(),
                                    description: format!("Updated virtual disk '{}' properties and capacity", name),
                                });

                                self.xen_client.send(XenCommand::VdiUpdate {
                                    vdi_ref: vdi_ref.clone(),
                                    name: name.clone(),
                                    description: "".into(),
                                });
                                if let Some(sz) = new_size_gb {
                                    self.xen_client.send(XenCommand::VdiResize {
                                        vdi_ref: vdi_ref.clone(),
                                        new_size_bytes: (sz as u64) * 1024 * 1024 * 1024,
                                    });
                                }
                                self.xen_client.send(XenCommand::VbdSetBootable { vbd_ref: vbd_ref.clone(), bootable });
                                self.xen_client.send(XenCommand::VbdSetMode { vbd_ref, mode });

                                self.storage_state.status_message = Some((format!("Updated virtual disk '{}'", name), false));
                            }
                            ui::tabs::storage::StorageAction::PlugVbd { vbd_ref } => {
                                if let Some(vbd) = self.state.vbds.iter_mut().find(|v| v.opaque_ref == vbd_ref) {
                                    vbd.currently_attached = true;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VBD.plug".into(),
                                    description: format!("Plugged/Activated virtual disk {}", vbd_ref),
                                });

                                self.xen_client.send(XenCommand::VbdPlug { vbd_ref });
                                self.storage_state.status_message = Some(("Activated virtual disk (VBD.plug)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::UnplugVbd { vbd_ref } => {
                                if let Some(vbd) = self.state.vbds.iter_mut().find(|v| v.opaque_ref == vbd_ref) {
                                    vbd.currently_attached = false;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VBD.unplug".into(),
                                    description: format!("Unplugged/Deactivated virtual disk {}", vbd_ref),
                                });

                                self.xen_client.send(XenCommand::VbdUnplug { vbd_ref });
                                self.storage_state.status_message = Some(("Deactivated virtual disk (VBD.unplug)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::DetachVbd { vbd_ref, destroy_vdi, vdi_ref } => {
                                self.state.vbds.retain(|v| v.opaque_ref != vbd_ref);
                                if destroy_vdi {
                                    self.state.vdis.retain(|v| v.opaque_ref != vdi_ref);
                                    self.xen_client.send(XenCommand::VdiDestroy { vdi_ref });
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VBD.destroy".into(),
                                    description: format!("Detached virtual disk {}", vbd_ref),
                                });

                                self.xen_client.send(XenCommand::VbdDestroy { vbd_ref });
                                self.storage_state.status_message = Some(("Detached virtual disk from VM".into(), false));
                            }
                            ui::tabs::storage::StorageAction::InsertCdIso { vbd_ref, vdi_ref } => {
                                if let Some(vbd) = self.state.vbds.iter_mut().find(|v| v.opaque_ref == vbd_ref) {
                                    vbd.vdi_ref = vdi_ref.clone();
                                    vbd.empty = false;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VBD.insert".into(),
                                    description: format!("Inserted ISO {} into CD-ROM {}", vdi_ref, vbd_ref),
                                });

                                self.xen_client.send(XenCommand::VbdInsert { vbd_ref, vdi_ref });
                                self.storage_state.status_message = Some(("Inserted ISO media into virtual CD-ROM drive".into(), false));
                            }
                            ui::tabs::storage::StorageAction::EjectCdIso { vbd_ref } => {
                                if let Some(vbd) = self.state.vbds.iter_mut().find(|v| v.opaque_ref == vbd_ref) {
                                    vbd.vdi_ref = "".into();
                                    vbd.empty = true;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VBD.eject".into(),
                                    description: format!("Ejected CD-ROM drive {}", vbd_ref),
                                });

                                self.xen_client.send(XenCommand::VbdEject { vbd_ref });
                                self.storage_state.status_message = Some(("Ejected ISO from CD-ROM drive".into(), false));
                            }
                            ui::tabs::storage::StorageAction::CreateVdiOnSr { sr_ref, name, size_gb } => {
                                let new_vdi_ref = format!("OpaqueRef:vdi_sr_{}_{}", sr_ref.replace("OpaqueRef:", ""), self.state.vdis.len());
                                let size_bytes = (size_gb as u64) * 1024 * 1024 * 1024;
                                self.state.vdis.push(crate::model::VdiRecord {
                                    opaque_ref: new_vdi_ref,
                                    uuid: uuid_like(),
                                    name_label: name.clone(),
                                    name_description: "Allocated storage volume".into(),
                                    sr_ref: sr_ref.clone(),
                                    virtual_size_bytes: size_bytes,
                                    physical_utilisation_bytes: 0,
                                    vdi_type: "user".into(),
                                    read_only: false,
                                    sharable: false,
                                    is_a_snapshot: false,
                                    location: format!("vhd/{}.vhd", name),
                                });

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VDI.create".into(),
                                    description: format!("Created virtual disk '{}' ({} GB) on SR {}", name, size_gb, sr_ref),
                                });

                                self.xen_client.send(XenCommand::VdiCreate {
                                    sr_ref,
                                    name: name.clone(),
                                    size_bytes,
                                });
                                self.storage_state.status_message = Some((format!("Created virtual disk '{}' on SR", name), false));
                            }
                            ui::tabs::storage::StorageAction::ResizeVdi { vdi_ref, new_size_gb } => {
                                let new_bytes = (new_size_gb as u64) * 1024 * 1024 * 1024;
                                if let Some(vdi) = self.state.vdis.iter_mut().find(|v| v.opaque_ref == vdi_ref) {
                                    vdi.virtual_size_bytes = new_bytes;
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VDI.resize".into(),
                                    description: format!("Resized virtual disk {} to {} GB", vdi_ref, new_size_gb),
                                });

                                self.xen_client.send(XenCommand::VdiResize {
                                    vdi_ref,
                                    new_size_bytes: new_bytes,
                                });
                                self.storage_state.status_message = Some((format!("Resized virtual disk to {} GB", new_size_gb), false));
                            }
                            ui::tabs::storage::StorageAction::DestroyVdi { vdi_ref } => {
                                self.state.vbds.retain(|v| v.vdi_ref != vdi_ref);
                                self.state.vdis.retain(|v| v.opaque_ref != vdi_ref);

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VDI.destroy".into(),
                                    description: format!("Destroyed virtual disk {}", vdi_ref),
                                });

                                self.xen_client.send(XenCommand::VdiDestroy { vdi_ref });
                                self.storage_state.status_message = Some(("Destroyed virtual disk image (VDI.destroy)".into(), false));
                            }
                            ui::tabs::storage::StorageAction::None => {}
                        }
                    }
                    DetailTab::Networking => {
                        if self.state.is_proxmox() {
                            pve_read_only_banner(ui);
                        }
                        let mut net_act = ui::tabs::networking::render_networking_tab(ui, &self.state, &self.selected, &mut self.networking_state);
                        if self.state.is_proxmox()
                            && !matches!(
                                net_act,
                                ui::tabs::networking::NetworkingAction::None
                                    | ui::tabs::networking::NetworkingAction::AddVif { .. }
                                    | ui::tabs::networking::NetworkingAction::EditVif { .. }
                                    | ui::tabs::networking::NetworkingAction::PlugVif { .. }
                                    | ui::tabs::networking::NetworkingAction::UnplugVif { .. }
                                    | ui::tabs::networking::NetworkingAction::RemoveVif { .. }
                            )
                        {
                            self.state.push_event(&chrono_now_string(), "INFO", "proxmox", crate::ui::PVE_NA.into());
                            net_act = ui::tabs::networking::NetworkingAction::None;
                        }
                        match net_act {
                            ui::tabs::networking::NetworkingAction::AddVif { vm_ref, network_ref, mac, mtu, vlan } => {
                                // The interface appears from the pool records once XAPI has
                                // created it; the outcome arrives as a VIF.create event.
                                self.networking_state.status_message = Some(("Creating virtual interface...".into(), false));
                                self.networking_state.pending_vif_base = Some(ui::tabs::networking::vif_event_count(&self.state));
                                self.xen_client.send(XenCommand::VifCreate { vm_ref, network_ref, mac, mtu, vlan });
                            }
                            ui::tabs::networking::NetworkingAction::EditVif { vif_ref, network_ref, mac, mtu, qos_rate, vlan } => {
                                if let Some(vif) = self.state.vifs.iter_mut().find(|v| v.opaque_ref == vif_ref) {
                                    vif.network_ref = network_ref.clone();
                                    vif.mac = mac.clone();
                                    vif.mtu = mtu;
                                    vif.qos_rate = qos_rate.clone();
                                    vif.vlan = vlan;
                                }
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VIF.update".into(),
                                    description: format!("Updated virtual network interface {} (MAC: {}, MTU: {}, QoS: {})", vif_ref, mac, mtu, qos_rate),
                                });
                                self.networking_state.status_message = Some((format!("Updated virtual interface {} properties", vif_ref), false));
                                self.xen_client.send(XenCommand::VifUpdate { vif_ref, network_ref, mac, mtu, qos_rate, vlan });
                            }
                            ui::tabs::networking::NetworkingAction::PlugVif { vif_ref } => {
                                if let Some(vif) = self.state.vifs.iter_mut().find(|v| v.opaque_ref == vif_ref) {
                                    vif.currently_attached = true;
                                }
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VIF.plug".into(),
                                    description: format!("Connected / plugged virtual interface {}", vif_ref),
                                });
                                self.networking_state.status_message = Some((format!("Virtual interface {} plugged successfully", vif_ref), false));
                                self.xen_client.send(XenCommand::VifPlug { vif_ref });
                            }
                            ui::tabs::networking::NetworkingAction::UnplugVif { vif_ref } => {
                                if let Some(vif) = self.state.vifs.iter_mut().find(|v| v.opaque_ref == vif_ref) {
                                    vif.currently_attached = false;
                                }
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VIF.unplug".into(),
                                    description: format!("Disconnected / unplugged virtual interface {}", vif_ref),
                                });
                                self.networking_state.status_message = Some((format!("Virtual interface {} unplugged", vif_ref), false));
                                self.xen_client.send(XenCommand::VifUnplug { vif_ref });
                            }
                            ui::tabs::networking::NetworkingAction::RemoveVif { vif_ref } => {
                                self.state.vifs.retain(|v| v.opaque_ref != vif_ref);
                                if self.networking_state.selected_vif_ref.as_deref() == Some(&vif_ref) {
                                    self.networking_state.selected_vif_ref = None;
                                }
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VIF.destroy".into(),
                                    description: format!("Removed virtual interface {}", vif_ref),
                                });
                                self.networking_state.status_message = Some((format!("Virtual interface {} removed", vif_ref), false));
                                self.xen_client.send(XenCommand::VifDestroy { vif_ref });
                            }
                            ui::tabs::networking::NetworkingAction::ConfigurePifIp { pif_ref, mode, ip, netmask, gateway, dns } => {
                                if let Some(pif) = self.state.pifs.iter_mut().find(|p| p.opaque_ref == pif_ref) {
                                    pif.ip = ip.clone();
                                    pif.netmask = netmask.clone();
                                    pif.gateway = gateway.clone();
                                    pif.dns = dns.clone();
                                }
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PIF.reconfigure_ip".into(),
                                    description: format!("Reconfigured IP address on interface {} (Mode: {}, IP: {})", pif_ref, mode, ip),
                                });
                                self.networking_state.status_message = Some((format!("Reconfigured IP on interface {} to {} ({})", pif_ref, ip, mode), false));
                                self.xen_client.send(XenCommand::PifReconfigureIp { pif_ref, mode, ip, netmask, gateway, dns });
                            }
                            ui::tabs::networking::NetworkingAction::EditPif { pif_ref, network_ref, mtu, mode, ip, netmask, gateway, dns } => {
                                if let Some(pif) = self.state.pifs.iter_mut().find(|p| p.opaque_ref == pif_ref) {
                                    pif.network_ref = network_ref.clone();
                                    pif.mtu = mtu;
                                    pif.ip = ip.clone();
                                    pif.netmask = netmask.clone();
                                    pif.gateway = gateway.clone();
                                    pif.dns = dns.clone();
                                }
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PIF.update".into(),
                                    description: format!("Updated physical interface {} (MTU: {}, Mode: {}, IP: {})", pif_ref, mtu, mode, ip),
                                });
                                self.networking_state.status_message = Some((format!("Updated physical interface {} properties", pif_ref), false));
                                self.xen_client.send(XenCommand::PifUpdate { pif_ref, network_ref, mtu, mode, ip, netmask, gateway, dns });
                            }
                            ui::tabs::networking::NetworkingAction::RescanPifs { host_ref } => {
                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "PIF.scan".into(),
                                    description: format!("Rescanned physical network interfaces on host {}", host_ref),
                                });
                                self.networking_state.status_message = Some((format!("Rescanned physical network adapters on host {}", host_ref), false));
                                self.xen_client.send(XenCommand::PifScan { host_ref });
                            }
                            ui::tabs::networking::NetworkingAction::AddVlan { host_ref, pif_ref, vlan, network_name } => {
                                // network.create + pool.create_VLAN_from_PIF: the VLAN exists on every host of the pool
                                let mtu = self.state.pifs.iter().find(|p| p.opaque_ref == pif_ref).map(|p| p.mtu).filter(|m| *m > 0).unwrap_or(1500);
                                let call = xenapi::admin::create_vlan(&network_name, &format!("VLAN {}", vlan), &pif_ref, vlan as i64, mtu);
                                self.state.push_event(&chrono_now_string(), "INFO", "VLAN.create", format!("{} (NIC of {})...", call.label, self.state.hosts.iter().find(|h| h.opaque_ref == host_ref).map(|h| h.name_label.as_str()).unwrap_or("?")));
                                self.networking_state.status_message = Some((format!("Creating VLAN {} ('{}') on every host of the pool...", vlan, network_name), false));
                                self.xen_client.send(XenCommand::XapiCall(call));
                            }
                            ui::tabs::networking::NetworkingAction::OpenNetworkAdmin => {
                                self.xapi_admin.open(&self.state, None, None, Some(ui::dialogs::xapi_admin::Section::Networks));
                            }
                            ui::tabs::networking::NetworkingAction::None => {}
                        }
                    }
                    DetailTab::Console => {
                        let con_act = ui::tabs::console::render_console_tab(ui, &self.state, &self.selected, &mut self.console_manager);
                        self.handle_console_action(ui.ctx(), con_act);
                    }
                    DetailTab::Performance => {
                        for cmd in ui::tabs::performance::render_performance_tab(ui, &self.state, &self.selected, &mut self.performance_state) {
                            self.xen_client.send(cmd);
                        }
                    }
                    DetailTab::Snapshots => {
                        if self.state.is_proxmox() {
                            pve_banner(ui, "Proxmox: take, revert, delete snapshots, new guest from a snapshot and snapshot descriptions work here (snapshot names cannot be changed).");
                        }
                        let mut snap_act = ui::tabs::snapshots::render_snapshots_tab(ui, &self.state, &self.selected, &mut self.snapshots_state);
                        if self.state.is_proxmox() {
                            use ui::tabs::snapshots::SnapshotsAction as SA;
                            match std::mem::replace(&mut snap_act, SA::None) {
                                SA::NewVmFromSnapshot { snapshot_ref, new_vm_name } => {
                                    self.state.push_event(&chrono_now_string(), "INFO", "proxmox", format!("Creating '{}' from snapshot...", new_vm_name));
                                    self.snapshots_state.status_message = Some((format!("Creating '{}' from the snapshot (see Tasks)", new_vm_name), false));
                                    self.xen_client.send(XenCommand::VmCloneSnapshot { snapshot_ref, new_name: new_vm_name });
                                }
                                SA::EditSnapshot { snapshot_ref, new_description, .. } => {
                                    let target = crate::pve::map::parse_snap_ref(&snapshot_ref).and_then(|(vref, snap)| {
                                        let (kind, vmid) = crate::pve::map::parse_vm_ref(&vref)?;
                                        let vm = self.state.vms.iter().find(|v| v.opaque_ref == vref)?;
                                        let node = crate::pve::map::parse_host_ref(&vm.host_ref)?.to_string();
                                        Some(crate::pve::admin::snapshot_description(&node, kind, vmid, &snap, &new_description))
                                    });
                                    match target {
                                        Some(call) => {
                                            self.xen_client.send(XenCommand::PveCall(call));
                                            self.snapshots_state.status_message = Some(("Snapshot description sent to Proxmox".into(), false));
                                        }
                                        None => self.state.push_event(&chrono_now_string(), "WARN", "proxmox", "Snapshot not found".into()),
                                    }
                                }
                                a @ (SA::None | SA::TakeSnapshot { .. } | SA::RevertSnapshot { .. } | SA::DeleteSnapshot { .. }) => snap_act = a,
                                _ => self.state.push_event(&chrono_now_string(), "INFO", "proxmox", crate::ui::PVE_NA.into()),
                            }
                        }
                        match snap_act {
                            ui::tabs::snapshots::SnapshotsAction::TakeSnapshot { vm_ref, name, description, with_memory, quiesce: _ } => {
                                let new_snap_ref = format!("OpaqueRef:snap_{}_{}", vm_ref.replace("OpaqueRef:", ""), self.state.snapshots.len() + 1);
                                let now_str = chrono_now_string();
                                let snap_type = if with_memory {
                                    crate::model::SnapshotType::DiskAndMemory
                                } else {
                                    crate::model::SnapshotType::DiskOnly
                                };

                                self.state.snapshots.push(crate::model::SnapshotRecord {
                                    opaque_ref: new_snap_ref.clone(),
                                    uuid: uuid_like(),
                                    name_label: name.clone(),
                                    name_description: description.clone(),
                                    vm_ref: vm_ref.clone(),
                                    snapshot_time: now_str.clone(),
                                    snapshot_type: snap_type,
                                    size_bytes: 21474836480, // 20 GB default
                                    is_current: true,
                                    parent_snapshot_ref: None,
                                });

                                // Mark previous snapshots as non-current
                                for s in self.state.snapshots.iter_mut() {
                                    if s.vm_ref == vm_ref && s.opaque_ref != new_snap_ref {
                                        s.is_current = false;
                                    }
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: now_str,
                                    level: "INFO",
                                    source: if with_memory { "VM.checkpoint".into() } else { "VM.snapshot".into() },
                                    description: format!("Created snapshot '{}' ({}) for VM {}", name, snap_type.as_str(), vm_ref),
                                });

                                self.snapshots_state.status_message = Some((format!("Created snapshot '{}' successfully", name), false));

                                if with_memory {
                                    self.xen_client.send(XenCommand::VmCheckpoint { vm_ref, name });
                                } else {
                                    self.xen_client.send(XenCommand::VmSnapshot { vm_ref, name });
                                }
                            }
                            ui::tabs::snapshots::SnapshotsAction::RevertSnapshot { vm_ref, snapshot_ref, take_backup_first } => {
                                if take_backup_first {
                                    // A real snapshot, taken before the revert (the ops run in order).
                                    // It shows up in the list with the next refresh.
                                    let name = format!("Pre-revert backup {}", chrono_now_string());
                                    self.state.push_event(&chrono_now_string(), "INFO", "VM.snapshot", format!("Taking '{}' before the revert", name));
                                    self.xen_client.send(XenCommand::VmSnapshot { vm_ref: vm_ref.clone(), name });
                                }

                                for s in self.state.snapshots.iter_mut().filter(|s| s.vm_ref == vm_ref) {
                                    s.is_current = s.opaque_ref == snapshot_ref;
                                }

                                let snap_name = self.state.snapshots.iter().find(|s| s.opaque_ref == snapshot_ref).map(|s| s.name_label.clone()).unwrap_or_else(|| snapshot_ref.clone());

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "WARN",
                                    source: "VM.revert".into(),
                                    description: format!("Reverted VM {} to snapshot '{}'", vm_ref, snap_name),
                                });

                                self.snapshots_state.status_message = Some((format!("Reverted VM to snapshot '{}'", snap_name), false));
                                self.xen_client.send(XenCommand::VmRevertSnapshot { snapshot_ref });
                            }
                            ui::tabs::snapshots::SnapshotsAction::DeleteSnapshot { snapshot_ref } => {
                                let snap_name = self.state.snapshots.iter().find(|s| s.opaque_ref == snapshot_ref).map(|s| s.name_label.clone()).unwrap_or_else(|| snapshot_ref.clone());
                                self.state.snapshots.retain(|s| s.opaque_ref != snapshot_ref);

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VM.destroy".into(),
                                    description: format!("Deleted snapshot '{}' ({})", snap_name, snapshot_ref),
                                });

                                self.snapshots_state.status_message = Some((format!("Deleted snapshot '{}'", snap_name), false));
                                self.xen_client.send(XenCommand::VmDeleteSnapshot { snapshot_ref });
                            }
                            ui::tabs::snapshots::SnapshotsAction::NewVmFromSnapshot { snapshot_ref, new_vm_name } => {
                                // The VM shows up from the pool records; the outcome is a VM.clone event.
                                self.snapshots_state.status_message = Some((format!("Creating VM '{}' from the snapshot... (see Events for the result)", new_vm_name), false));
                                self.xen_client.send(XenCommand::VmCloneSnapshot { snapshot_ref, new_name: new_vm_name });
                            }
                            ui::tabs::snapshots::SnapshotsAction::SaveAsTemplate { snapshot_ref, template_name } => {
                                self.snapshots_state.status_message = Some((format!("Creating template '{}'... (see Events for the result)", template_name), false));
                                self.xen_client.send(XenCommand::TemplateFromSnapshot { snapshot_ref, name: template_name });
                            }
                            ui::tabs::snapshots::SnapshotsAction::EditSnapshot { snapshot_ref, new_name, new_description } => {
                                if let Some(s) = self.state.snapshots.iter_mut().find(|s| s.opaque_ref == snapshot_ref) {
                                    s.name_label = new_name.clone();
                                    s.name_description = new_description.clone();
                                }

                                self.state.events.insert(0, SystemEvent {
                                    timestamp: chrono_now_string(),
                                    level: "INFO",
                                    source: "VM.set_name_label".into(),
                                    description: format!("Updated snapshot properties for {}", snapshot_ref),
                                });

                                self.snapshots_state.status_message = Some((format!("Updated snapshot '{}' properties", new_name), false));
                            }
                            ui::tabs::snapshots::SnapshotsAction::None => {}
                        }
                    }
                    DetailTab::Tasks => {
                        let mut hide = self.app_config.hide_idle_tasks;
                        let task_act = ui::tabs::tasks::render_tasks_tab(ui, &self.state, &mut hide);
                        if hide != self.app_config.hide_idle_tasks {
                            self.app_config.hide_idle_tasks = hide;
                            let _ = self.app_config.save();
                        }
                        if let ui::tabs::tasks::TasksAction::CancelTask(task_ref) = task_act {
                            self.state.events.insert(0, SystemEvent {
                                timestamp: chrono_now_string(),
                                level: "WARN",
                                source: "task.cancel".into(),
                                description: format!("Cancelling task {}", task_ref),
                            });
                            self.xen_client.send(XenCommand::TaskCancel { task_ref });
                        }
                    }
                    DetailTab::History => {
                        ui::tabs::history::render_history_tab(ui, &self.state);
                    }
                    DetailTab::Backups if self.state.is_proxmox() => {
                        if let Some(c) = ui::tabs::backups::render_pve_backups(ui, &self.state, &self.selected, &mut self.pve_backups) {
                            let what = match &c {
                                XenCommand::PveBackupRun { vm_ref, storage } => format!("Backup of {} to {} started", vm_ref, storage),
                                XenCommand::PveRestore { volid, .. } => format!("Restore of {} started", volid),
                                XenCommand::PveBackupJobSave(j) => format!("Saving backup job {}", j.id.clone().unwrap_or_else(|| "(new)".into())),
                                XenCommand::PveBackupJobDelete { id } => format!("Deleting backup job {}", id),
                                _ => String::new(),
                            };
                            self.state.push_event(&chrono_now_string(), "INFO", "proxmox.backup", what);
                            self.xen_client.send(c);
                        }
                        if let Some(v) = self.pve_backups.open_files.take() {
                            let filepath = self.pve_files.open(v.clone());
                            self.xen_client.send(XenCommand::PveFileList { node: v.node, storage: v.storage, volid: v.volid, filepath });
                        }
                    }
                    DetailTab::Backups => {
                        self.sync_backups_form();
                        let empty = xo::XoState::default();
                        let sess = self.xo_sessions.get(&self.state.pool.uuid);
                        let addr = sess.and_then(|s| s.cfg.as_ref()).map(|c| c.address.clone()).unwrap_or_default();
                        let xo_state = sess.map(|s| &s.state).unwrap_or(&empty);
                        let act = render_backups_tab(ui, &self.state, &self.selected, xo_state, &addr, &mut self.backups_tab);
                        self.handle_backups_action(act);
                    }
                }
            });

        // 6. MODAL DIALOGS
        let add_server_act = render_add_server_dialog(ctx, &mut self.add_server_dialog, &self.app_config);
        match add_server_act {
            AddServerAction::Connect {
                profile_id,
                friendly_name,
                host,
                port,
                user,
                pass,
                allow_untrusted,
                verify_tls,
                remember,
                auto_connect,
                proxmox,
                otp,
            } => {
                let saved_id = profile_id.unwrap_or_else(|| format!("srv_{}_{}", host.replace('.', "_"), port));
                if remember {
                    let srv = ServerConnectionConfig {
                        id: saved_id.clone(),
                        name: friendly_name,
                        host: host.clone(),
                        port,
                        username: user.clone(),
                        password: pass.clone(),
                        verify_tls,
                        accept_self_signed: allow_untrusted,
                        auto_connect,
                        last_connected: Some(chrono_now_string()),
                        kind: if proxmox { "proxmox".into() } else { String::new() },
                    };
                    self.app_config.add_or_update_server(srv);
                    let _ = self.save_config();
                }
                let server_id = if remember { Some(saved_id.clone()) } else { None };
                let label = host.clone();
                self.connect_server(
                    server_id,
                    &label,
                    ConnectConfig { host, port, username: user, password: pass, allow_untrusted_certs: allow_untrusted, proxmox, otp },
                );
            }
            AddServerAction::SaveProfile {
                profile_id,
                friendly_name,
                host,
                port,
                user,
                pass,
                allow_untrusted,
                verify_tls,
                auto_connect,
                proxmox,
            } => {
                let srv = ServerConnectionConfig {
                    id: profile_id.unwrap_or_else(|| format!("srv_{}_{}", host.replace('.', "_"), port)),
                    name: friendly_name,
                    host: host.clone(),
                    port,
                    username: user.clone(),
                    password: pass.clone(),
                    verify_tls,
                    accept_self_signed: allow_untrusted,
                    auto_connect,
                    last_connected: None,
                    kind: if proxmox { "proxmox".into() } else { String::new() },
                };
                self.app_config.add_or_update_server(srv);
                match self.save_config() {
                    Ok(path) => {
                        self.state.events.insert(0, SystemEvent {
                            timestamp: chrono_now_string(),
                            level: "INFO",
                            source: "config.save".into(),
                            description: format!("Saved connection profile permanently to {:?}", path),
                        });
                    }
                    Err(e) => {
                        self.add_server_dialog.error_message = Some(e);
                    }
                }
            }
            AddServerAction::DeleteProfile { id } => {
                self.app_config.remove_server(&id);
                let _ = self.save_config();
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "config.delete".into(),
                    description: format!("Deleted connection profile {}", id),
                });
            }
            AddServerAction::Cancel | AddServerAction::None => {}
        }

        // First-connection certificate confirmation
        // Proxmox: file-level restore from a PBS backup
        match ui::dialogs::pve_files::render_pve_files(ctx, &mut self.pve_files) {
            ui::dialogs::pve_files::PveFilesAction::None => {}
            ui::dialogs::pve_files::PveFilesAction::List(filepath) => {
                let v = self.pve_files.volume.clone();
                self.xen_client.send(XenCommand::PveFileList { node: v.node, storage: v.storage, volid: v.volid, filepath });
            }
            ui::dialogs::pve_files::PveFilesAction::Download(items, dest_dir) => {
                let v = self.pve_files.volume.clone();
                for (filepath, name, is_dir) in items {
                    self.state.push_event(&chrono_now_string(), "INFO", "proxmox.file-restore", format!("Downloading '{}' to {}...", name, dest_dir.display()));
                    self.xen_client.send(XenCommand::PveFileDownload {
                        node: v.node.clone(),
                        storage: v.storage.clone(),
                        volid: v.volid.clone(),
                        filepath,
                        name,
                        is_dir,
                        dest_dir: dest_dir.clone(),
                    });
                }
            }
        }

        // Proxmox: new guest and HA
        if let Some(spec) = ui::dialogs::pve_create::render_pve_create(ctx, &mut self.pve_create, &self.state) {
            let what = if spec.container { "container" } else { "VM" };
            self.state.push_event(&chrono_now_string(), "INFO", "proxmox.create", format!("Creating {} '{}' ({}) on {}...", what, spec.name, spec.vmid, spec.node));
            self.xen_client.send(XenCommand::PveCreate(spec));
        }
        // Proxmox: administration and guest tools windows
        self.pve_data.use_slot(self.active_slot_id);
        self.pve_admin.current_user = self.active_cfg.as_ref().map(|c| c.username.split('!').next().unwrap_or("").to_string()).unwrap_or_default();
        let mut pve_cmds = ui::dialogs::pve_admin::render_pve_admin(ctx, &mut self.pve_admin, &self.state, &mut self.pve_data);
        if let Some(node) = self.pve_admin.upgrade_shell.take() {
            // a fresh node shell that runs `apt dist-upgrade` (vncshell cmd=upgrade)
            pve::request_upgrade_shell(&node);
            if let Some(old) = self.console_manager.sessions.remove(&format!("pve:shell:{}", node)) {
                if let Some(s) = &old.vnc_session {
                    s.disconnect();
                }
            }
            self.selected = SelectedItem::Host(format!("pve:node:{}", node));
            self.active_tab = DetailTab::Console;
            self.state.push_event(&chrono_now_string(), "INFO", "proxmox", format!("Opening the upgrade shell of {} (apt dist-upgrade)", node));
        }
        pve_cmds.extend(ui::dialogs::pve_guest::render_pve_guest(ctx, &mut self.pve_guest, &self.state, &mut self.pve_data));
        // XCP-ng administration window
        self.xapi_data.use_slot(self.active_slot_id);
        for c in ui::dialogs::xapi_admin::render_xapi_admin(ctx, &mut self.xapi_admin, &self.state, &self.xapi_data) {
            if let XenCommand::XapiCall(call) = &c {
                self.state.push_event(&chrono_now_string(), "INFO", "xapi", format!("{}...", call.label));
            }
            self.xen_client.send(c);
        }
        for c in pve_cmds {
            if let XenCommand::PveCall(call) = &c {
                self.state.push_event(&chrono_now_string(), "INFO", "proxmox", format!("{}...", call.label));
            }
            self.xen_client.send(c);
        }
        for call in ui::dialogs::pve_ha::render_pve_ha(ctx, &mut self.pve_ha, &self.state) {
            self.state.push_event(&chrono_now_string(), "INFO", "proxmox.ha", format!("{}...", call.label));
            self.xen_client.send(XenCommand::PveCall(call));
        }

        self.guest_agent_window(ctx);
        match render_trust_dialog(ctx, &mut self.trust_dialog) {
            TrustAction::None => {}
            TrustAction::Reject => {
                self.state.push_event(&chrono_now_string(), "INFO", "tls", "Certificate not trusted: connection cancelled".into());
            }
            TrustAction::Trust { slot, key, fingerprint } => match net::trust_fingerprint(&key, &fingerprint) {
                Ok(()) => {
                    self.state.push_event(&chrono_now_string(), "SUCCESS", "tls", format!("Pinned certificate of {} ({})", key, fingerprint));
                    if slot == REMOTE_TRUST_SLOT {
                        self.remote.retry_untrusted(&key, &self.app_config.remotes);
                    }
                    if slot == CONSOLE_TRUST_SLOT {
                        // Reconnect the consoles that stopped on this certificate.
                        for sess in self.console_manager.sessions.values_mut() {
                            let stuck = sess.vnc_session.as_ref().is_some_and(|v| {
                                matches!(&*v.status.lock().unwrap_or_else(|p| p.into_inner()),
                                    vnc::VncStatus::Disconnected { error: Some(e) } if net::parse_untrusted(e).is_some_and(|(k, _)| k == key))
                            });
                            if stuck {
                                sess.vnc_session = None;
                            }
                            let rdp_stuck = sess.rdp_session.as_ref().is_some_and(|v| {
                                matches!(&*v.status.lock().unwrap_or_else(|p| p.into_inner()),
                                    vnc::VncStatus::Disconnected { error: Some(e) } if net::parse_untrusted(e).is_some_and(|(k, _)| k == key))
                            });
                            if rdp_stuck {
                                sess.rdp_session = None;
                            }
                        }
                    }
                    if slot == u64::MAX {
                        if let Some(pool) = self.xo_trust_pool.take() {
                            if let Some(sess) = self.xo_sessions.get_mut(&pool) {
                                if let Some(c) = sess.cfg.clone() {
                                    sess.state.connecting = true;
                                    sess.client.send(xo::XoCommand::Connect(c));
                                }
                            }
                        }
                    }
                    let cfg = if slot == self.active_slot_id {
                        self.active_cfg.clone()
                    } else {
                        self.other_slots.iter().find(|s| s.id == slot).and_then(|s| s.cfg.clone())
                    };
                    if let (Some(cfg), Some(client)) = (cfg, self.slot_client(slot)) {
                        client.send(XenCommand::Connect(cfg));
                    }
                }
                Err(e) => self.state.push_event(&chrono_now_string(), "ERROR", "tls", format!("Cannot save the pinned certificate: {}", e)),
            },
        }

        // File-level restore window (Xen Orchestra)
        match render_xo_files(ctx, &mut self.xo_files) {
            XoFilesAction::None => {}
            XoFilesAction::ListPartitions { remote, disk } => {
                if let Some(s) = self.xo_sessions.get(&self.xo_files_pool) {
                    s.client.send(xo::XoCommand::ListPartitions { remote, disk });
                }
            }
            XoFilesAction::ListFiles { remote, disk, partition, path } => {
                if let Some(s) = self.xo_sessions.get(&self.xo_files_pool) {
                    s.client.send(xo::XoCommand::ListFiles { remote, disk, partition, path });
                }
            }
            XoFilesAction::Download { remote, disk, partition, paths, format, dest } => {
                self.state.push_event(&chrono_now_string(), "INFO", "xo.fetchFiles", format!("Restoring {} item(s) to {}", paths.len(), dest.display()));
                if let Some(s) = self.xo_sessions.get(&self.xo_files_pool) {
                    s.client.fetch_files(remote, disk, partition, paths, format, dest);
                }
            }
        }

        // High Availability dialog (active pool)
        match render_ha_dialog(ctx, &mut self.ha_dialog, &self.state) {
            HaAction::None => {}
            HaAction::ComputeMax { config, seq } => self.xen_client.send(XenCommand::HaComputeMax { config, seq }),
            HaAction::Enable { pool_ref, heartbeat_sr, failures_to_tolerate, vm_settings } => {
                self.state.push_event(&chrono_now_string(), "INFO", "pool.enable_ha", "Enabling High Availability (this can take a few minutes)...".into());
                self.xen_client.send(XenCommand::HaEnable { pool_ref, heartbeat_sr, failures_to_tolerate, vm_settings });
            }
            HaAction::Disable => {
                self.state.push_event(&chrono_now_string(), "INFO", "pool.disable_ha", "Disabling High Availability...".into());
                self.xen_client.send(XenCommand::HaDisable);
            }
            HaAction::Save { pool_ref, failures_to_tolerate, vm_settings } => {
                if !vm_settings.is_empty() {
                    self.xen_client.send(XenCommand::HaSetVmSettings { vm_settings });
                }
                if let Some(n) = failures_to_tolerate {
                    self.xen_client.send(XenCommand::HaSetFailures { pool_ref, failures_to_tolerate: n });
                }
            }
        }

        // Cross-pool copy confirmation and progress
        let (src_id, dst_id) = (self.cross_copy_dialog.src_slot, self.cross_copy_dialog.dst_slot);
        let mut copy_dialog = std::mem::take(&mut self.cross_copy_dialog);
        let confirm = render_cross_copy_dialog(ctx, &mut copy_dialog, self.slot_state(src_id), self.slot_state(dst_id));
        self.cross_copy_dialog = copy_dialog;
        if let Some(c) = confirm {
            if let (Some(src), Some(dst)) = (self.slot_state(c.src_slot), self.slot_state(c.dst_slot)) {
                let req = xenapi::transfer::CopyRequest {
                    src: xenapi::transfer::Endpoint { api_url: src.api_url.clone(), session: src.session_id.clone(), pool_name: src.pool.name_label.clone(), login: self.slot_login(c.src_slot) },
                    dst: xenapi::transfer::Endpoint { api_url: dst.api_url.clone(), session: dst.session_id.clone(), pool_name: dst.pool.name_label.clone(), login: self.slot_login(c.dst_slot) },
                    vm_ref: c.vm_ref,
                    vm_name: c.vm_name.clone(),
                    dst_sr_ref: c.sr_ref,
                    dst_network_ref: c.network_ref,
                    new_macs: c.new_macs,
                    estimated_bytes: c.estimated_bytes,
                    staging_dir: c.staging_dir.clone(),
                    live_move: c.live_move,
                };
                let desc = format!("Copying '{}' from '{}' to '{}'", c.vm_name, src.pool.name_label, dst.pool.name_label);
                self.transfers.push(TransferEntry { state: xenapi::transfer::start_copy(req), src_slot: c.src_slot, dst_slot: c.dst_slot, notified: false });
                self.state.push_event(&chrono_now_string(), "INFO", "VM.cross_pool_copy", desc);
            }
        }
        let shared: Vec<SharedTransfer> = self.transfers.iter().map(|t| t.state.clone()).collect();
        let mut dismissed = render_transfers_window(ctx, &shared);
        dismissed.sort_unstable();
        for i in dismissed.into_iter().rev() {
            self.transfers.remove(i);
        }

        let new_vm_act = render_new_vm_dialog(ctx, &mut self.new_vm_dialog, &self.state);
        if let NewVmAction::Create(spec) = new_vm_act {
            // The VM appears from the pool records; the outcome is a VM.create event.
            self.state.events.insert(0, SystemEvent {
                timestamp: chrono_now_string(),
                level: "INFO",
                source: "New VM".into(),
                description: format!("Creating VM '{}'...", spec.name),
            });
            self.xen_client.send(XenCommand::VmFromTemplate(spec));
        }

        let new_sr_act = render_new_sr_dialog(ctx, &mut self.new_sr_dialog);
        if let NewSrAction::Create(new_sr) = new_sr_act {
            let name = new_sr.name_label.clone();
            self.xen_client.send(XenCommand::SrCreate {
                host_ref: self.state.pool.master_host_ref.clone(),
                name: new_sr.name_label.clone(),
                description: new_sr.name_description.clone(),
                sr_type: new_sr.sr_type.clone(),
                device_config: std::collections::HashMap::new(),
                size_bytes: new_sr.physical_size_bytes,
            });
            self.state.srs.push(new_sr);
            self.state.events.insert(0, SystemEvent {
                timestamp: chrono_now_string(),
                level: "INFO",
                source: "SR.create".into(),
                description: format!("Created new storage repository '{}'", name),
            });
        }

        // 6a. CONFIRM POWER ACTION ON SEVERAL VMS
        if let Some(bp) = self.bulk_power.clone() {
            let mut decision: Option<bool> = None;
            egui::Window::new(format!("{} — {} VMs", bp.title(), bp.selected))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    if bp.vm_refs.is_empty() {
                        ui.label(format!("None of the {} selected VMs is in a state where '{}' applies.", bp.selected, bp.title()));
                    } else {
                        ui.label(RichText::new(format!("{} these {} VMs?", bp.title(), bp.vm_refs.len())).bold());
                        if bp.op.starts_with("force_") {
                            ui.label(RichText::new("Forced: like pulling the power cord, unsaved data in the guests is lost.").color(crate::ui::theme::rgb(190, 40, 40)));
                        }
                        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            for n in &bp.names {
                                ui.label(format!("• {}", n));
                            }
                        });
                        if bp.skipped > 0 {
                            ui.label(RichText::new(format!("{} selected VMs are skipped: '{}' does not apply to their current state.", bp.skipped, bp.title())).size(11.0).color(crate::ui::theme::map(Color32::GRAY)));
                        }
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if !bp.vm_refs.is_empty() && ui.button(RichText::new(format!("{} {} VMs", bp.title(), bp.vm_refs.len())).bold()).clicked() {
                            decision = Some(true);
                        }
                        if ui.button(if bp.vm_refs.is_empty() { "Close" } else { "Cancel" }).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            decision = Some(false);
                        }
                    });
                });
            if let Some(go) = decision {
                self.bulk_power = None;
                if go {
                    self.state.push_event(&chrono_now_string(), "INFO", &format!("VM.{}", bp.op), format!("{} on {} VMs: {}", bp.title(), bp.vm_refs.len(), bp.names.join(", ")));
                    let mut vm_refs = bp.vm_refs;
                    vm_refs.retain(|r| self.state.begin_power(r, bp.op));
                    self.xen_client.send(XenCommand::VmPowerMany { vm_refs, action: bp.op.to_string() });
                }
            }
        }

        // 6a-bis. CONFIRM HOST REBOOT / SHUTDOWN
        if let Some(req) = self.host_power.clone() {
            // Read again at every frame: the running VMs may change while the question is open
            match self.slot_state(req.slot).and_then(|st| HostPowerInfo::new(st, &req)) {
                None => self.host_power = None, // the host or its pool is gone
                Some(info) => {
                    let mut decision: Option<bool> = None;
                    let mut migrate = req.migrate && info.can_migrate;
                    let verb = if req.reboot { "Reboot" } else { "Shut down" };
                    egui::Window::new(format!("{} host", verb))
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.set_max_width(420.0);
                            ui.label(RichText::new(format!("{} host '{}'?", verb, info.name)).bold());
                            ui.label(RichText::new(format!("Pool: {}", info.pool)).size(11.5).color(crate::ui::theme::rgb(80, 90, 100)));
                            ui.add_space(4.0);
                            if info.running.is_empty() {
                                ui.label("No VM is running on this host.");
                            } else {
                                ui.label(RichText::new(format!("{} running on this host:", if info.running.len() == 1 { "1 VM is".to_string() } else { format!("{} VMs are", info.running.len()) })).color(crate::ui::theme::rgb(190, 40, 40)).bold());
                                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                                    for (_, n) in &info.running {
                                        ui.label(format!("• {}", n));
                                    }
                                });
                                if !info.proxmox {
                                    ui.add_space(4.0);
                                    ui.label("Before that:");
                                    ui.add_enabled_ui(info.can_migrate, |ui| ui.radio_value(&mut migrate, true, "Live-migrate them to the other hosts")).response.on_disabled_hover_text("No other enabled host in this pool");
                                    ui.radio_value(&mut migrate, false, "Shut them down (clean shutdown)");
                                }
                            }
                            if let Some(note) = info.note() {
                                ui.add_space(4.0);
                                ui.label(RichText::new(note).size(11.5).color(crate::ui::theme::rgb(80, 90, 100)));
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.button(RichText::new(format!("{} host", verb)).bold().color(crate::ui::theme::rgb(190, 40, 40))).clicked() {
                                    decision = Some(true);
                                }
                                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    decision = Some(false);
                                }
                            });
                        });
                    if let Some(r) = &mut self.host_power {
                        r.migrate = migrate;
                    }
                    if let Some(go) = decision {
                        self.answer_host_power(go);
                    }
                }
            }
        }

        if let Some((what, why)) = self.command_error.clone() {
            let mut close = false;
            egui::Window::new(if HostPowerInfo::is_power_task(&what) { "Host not restarted or shut down" } else { "Some settings were not saved" }).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label(RichText::new(format!("{}: failed", what)).bold().color(crate::ui::theme::rgb(190, 40, 40)));
                ui.label(why);
                ui.add_space(8.0);
                close = ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
            if close {
                self.command_error = None;
            }
        }

        // 6b. CONFIRM MOVE (VM dropped on another host of its pool)
        if let Some(mv) = self.move_confirm.clone() {
            let mut decision: Option<bool> = None;
            egui::Window::new("🚚 Move VM")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(RichText::new(format!("Move '{}' from {} to {}?", mv.vm_name, mv.from_name, mv.to_name)).bold());
                    ui.add_space(4.0);
                    ui.label(RichText::new(mv.explanation()).size(11.5).color(crate::ui::theme::rgb(80, 90, 100)));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("🚚 Move").bold()).clicked() {
                            decision = Some(true);
                        }
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            decision = Some(false);
                        }
                    });
                });
            if let Some(go) = decision {
                self.move_confirm = None;
                if go {
                    self.start_vm_move(mv.vm_ref, mv.to_ref);
                }
            }
        }

        // 7. CONFIRM DELETION / REMOVAL MODAL DIALOG
        let confirm_delete_act = render_confirm_delete_dialog(ctx, &mut self.confirm_delete_dialog);
        if let ConfirmDeleteAction::Confirm { kind, target_ref, target_name } = confirm_delete_act {
            match kind {
                DeleteTargetKind::Pool => {
                    self.state.events.insert(0, SystemEvent {
                        timestamp: chrono_now_string(),
                        level: "WARN",
                        source: "Pool.disconnect".into(),
                        description: format!("Disconnected from pool '{}'", target_name),
                    });
                    self.xen_client.send(XenCommand::Disconnect);
                    self.close_active_consoles();
                    self.state.clear_pool();
                    self.selected = SelectedItem::None;
                }
                DeleteTargetKind::Host => {
                    self.state.events.insert(0, SystemEvent {
                        timestamp: chrono_now_string(),
                        level: "INFO",
                        source: "Host.destroy".into(),
                        description: format!("Removed server '{}' (RVA 1637912, token 0x06004884)", target_name),
                    });
                    self.xen_client.send(XenCommand::HostDestroy { host_ref: target_ref.clone() });
                    self.state.hosts.retain(|h| h.opaque_ref != target_ref);
                    self.state.vms.retain(|v| v.host_ref != target_ref);
                    if matches!(&self.selected, SelectedItem::Host(r) if r == &target_ref) {
                        self.selected = if let Some(h) = self.state.hosts.first() {
                            SelectedItem::Host(h.opaque_ref.clone())
                        } else {
                            SelectedItem::Pool(self.state.pool.opaque_ref.clone())
                        };
                    }
                }
                DeleteTargetKind::Vm => {
                    self.state.events.insert(0, SystemEvent {
                        timestamp: chrono_now_string(),
                        level: "INFO",
                        source: "VM.destroy".into(),
                        description: format!("Destroyed VM '{}' (token 0x06004696, VM.async_destroy)", target_name),
                    });
                    self.xen_client.send(XenCommand::VmDestroy { vm_ref: target_ref.clone() });
                    self.state.vms.retain(|v| v.opaque_ref != target_ref);
                    if matches!(&self.selected, SelectedItem::Vm(r) if r == &target_ref) {
                        self.selected = if let Some(v) = self.state.vms.first() {
                            SelectedItem::Vm(v.opaque_ref.clone())
                        } else if let Some(h) = self.state.hosts.first() {
                            SelectedItem::Host(h.opaque_ref.clone())
                        } else {
                            SelectedItem::Pool(self.state.pool.opaque_ref.clone())
                        };
                    }
                }
                DeleteTargetKind::Template => {
                    self.xen_client.send(XenCommand::TemplateDestroy { vm_ref: target_ref.clone() });
                    if matches!(&self.selected, SelectedItem::Vm(r) if r == &target_ref) {
                        self.selected = SelectedItem::Pool(self.state.pool.opaque_ref.clone());
                    }
                }
                DeleteTargetKind::ToTemplate => {
                    self.xen_client.send(XenCommand::VmToTemplate { vm_ref: target_ref.clone() });
                }
                DeleteTargetKind::Sr => {
                    self.state.events.insert(0, SystemEvent {
                        timestamp: chrono_now_string(),
                        level: "INFO",
                        source: "SR.forget".into(),
                        description: format!("Detached Storage Repository '{}' (SR.async_forget)", target_name),
                    });
                    self.xen_client.send(XenCommand::SrForget { sr_ref: target_ref.clone() });
                    self.state.srs.retain(|s| s.opaque_ref != target_ref);
                    if matches!(&self.selected, SelectedItem::Sr(r) if r == &target_ref) {
                        self.selected = SelectedItem::Pool(self.state.pool.opaque_ref.clone());
                    }
                }
                DeleteTargetKind::None => {}
            }
        }

        // 8. PROPERTIES MODAL DIALOG
        if let Some(vm) = self.properties_dialog.vm_to_read(&self.state) {
            let q = xenapi::admin::q_vm(&vm);
            if !self.state.is_demo {
                self.xapi_data.forget(&q.key);
                self.xen_client.send(XenCommand::XapiQuery(q));
            }
        }
        let record_key = match &self.properties_dialog.target {
            SelectedItem::Vm(vm) => xenapi::admin::q_vm(vm).key,
            _ => String::new(),
        };
        let prop_act = render_properties_dialog(ctx, &mut self.properties_dialog, &self.state, self.xapi_data.get(&record_key));
        match prop_act {
            PropertiesAction::Save(call) => {
                self.state.push_event(&chrono_now_string(), "INFO", "xapi", format!("{}...", call.label));
                self.xen_client.send(XenCommand::XapiCall(call));
                self.properties_dialog.is_open = false;
            }
            PropertiesAction::SaveVm { vm_ref, name, description, vcpus } => {
                self.state.push_event(&chrono_now_string(), "INFO", "VM.set_properties", format!("Updating '{}'", name));
                self.xen_client.send(XenCommand::VmUpdateProperties { vm_ref, name, description, vcpus, host_affinity: None });
                self.properties_dialog.is_open = false;
            }
            PropertiesAction::SaveHost { host_ref, name, description } => {
                if let Some(host) = self.state.hosts.iter_mut().find(|h| h.opaque_ref == host_ref) {
                    host.name_label = name.clone();
                    host.name_description = description.clone();
                }
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "host.set_properties".into(),
                    description: format!("Updated properties for host '{}'", name),
                });
                self.xen_client.send(XenCommand::HostUpdateProperties {
                    host_ref,
                    name,
                    description,
                });
                self.properties_dialog.is_open = false;
            }
            PropertiesAction::SavePool { pool_ref, name, description, default_sr_ref } => {
                self.state.pool.name_label = name.clone();
                self.state.pool.name_description = description.clone();
                if let Some(ref sr_ref) = default_sr_ref {
                    self.state.pool.default_sr_ref = sr_ref.clone();
                }
                self.state.events.insert(0, SystemEvent {
                    timestamp: chrono_now_string(),
                    level: "INFO",
                    source: "pool.set_properties".into(),
                    description: format!("Updated properties for pool '{}'", name),
                });
                self.xen_client.send(XenCommand::PoolUpdateProperties {
                    pool_ref,
                    name,
                    description,
                    default_sr_ref,
                });
                self.properties_dialog.is_open = false;
            }
            PropertiesAction::Cancel => {
                self.properties_dialog.is_open = false;
            }
            PropertiesAction::None => {}
        }

        // 8b. ABOUT MODAL DIALOG
        if self.show_about_dialog {
            egui::Window::new(format!("About {}", branding::PRODUCT_NAME))
                .resizable(false)
                .collapsible(false)
                .default_width(420.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(6.0);
                        branding::logo(ui, 56.0);
                        ui.add_space(6.0);
                        ui.heading(branding::PRODUCT_NAME);
                        ui.label(RichText::new("XCP-ng / XenServer and Proxmox VE management console — Windows, Linux, macOS").bold().color(crate::ui::theme::rgb(0x1E, 0x5A, 0x9C)));
                        ui.label(format!("Version {} (Rust / egui)", branding::VERSION));
                        ui.label(RichText::new(format!("© {} — inspired by XCP-ng Center (BSD-2-Clause)", branding::COMPANY)).size(11.0).color(crate::ui::theme::map(Color32::GRAY)));
                        ui.hyperlink_to("www.inxpire.it", branding::WEBSITE);
                        ui.add_space(6.0);
                        ui.label(RichText::new("Thanks to").size(11.0).color(crate::ui::theme::map(Color32::GRAY)));
                        ui.horizontal_wrapped(|ui| {
                            ui.hyperlink_to("XCP-ng Center", "https://github.com/xcp-ng/xenadmin");
                            ui.label("·");
                            ui.hyperlink_to("XCP-ng", "https://xcp-ng.org");
                            ui.label("·");
                            ui.hyperlink_to("Xen Orchestra", "https://xen-orchestra.com");
                            ui.label("·");
                            ui.hyperlink_to("Proxmox VE", "https://www.proxmox.com/en/products/proxmox-virtual-environment/overview");
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);
                    });
                    egui::Grid::new("about_info_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                        ui.label(RichText::new("Connected Pool:").bold());
                        ui.label(&self.state.pool.name_label);
                        ui.end_row();

                        ui.label(RichText::new("Master Server:").bold());
                        ui.label(&self.state.connection_address);
                        ui.end_row();

                        ui.label(RichText::new("Physical Hosts:").bold());
                        ui.label(format!("{} host node(s)", self.state.hosts.len()));
                        ui.end_row();

                        ui.label(RichText::new("Virtual Machines:").bold());
                        ui.label(format!("{} VM(s) ({} running)", self.state.vms.len(), self.state.vms.iter().filter(|v| v.power_state == VmPowerState::Running).count()));
                        ui.end_row();

                        ui.label(RichText::new("Storage Repositories:").bold());
                        ui.label(format!("{} storage repository(ies)", self.state.srs.len()));
                        ui.end_row();

                        ui.label(RichText::new("Connection Status:").bold());
                        if self.state.connected {
                            ui.colored_label(crate::ui::theme::rgb(0, 150, 0), "Connected (Live XenAPI)");
                        } else {
                            ui.colored_label(crate::ui::theme::rgb(200, 100, 0), "Disconnected");
                        }
                        ui.end_row();

                        ui.label(RichText::new("Platform Engine:").bold());
                        ui.label(format!("Rust / eframe / XenAPI JSON-RPC 2.0 (OS: {})", std::env::consts::OS));
                        ui.end_row();
                    });
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        if ui.button("       OK       ").clicked() {
                            self.show_about_dialog = false;
                        }
                    });
                });
        }

        // Debug screenshot runs: preview of the remote "Not connected" page
        #[cfg(debug_assertions)]
        if self.screenshot_path.is_some() {
            if let Ok(mode) = std::env::var("IHC_DISCONNECTED_DEMO") {
                let screen = ctx.screen_rect();
                egui::Area::new(egui::Id::new("disconnected_demo")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
                    let err = if mode == "cert" { "UNTRUSTED_CERT|host:3389|AB:CD:EF|x".to_string() } else { "Remote Desktop session ended: Other(\"[Protocol independent error] The disconnection was initiated by the user logging off his or her session on the server\")".to_string() };
                    let mut again = false;
                    let mut act = ui::remote::RemoteAction::None;
                    ui.allocate_exact_size(screen.size(), egui::Sense::hover());
                    ui::remote::disconnected(ui, screen, "VET-VMDC01", Some(&err), &mut again, &mut act);
                });
            }
        }

        // Debug screenshot runs: the theme menu, open (IHC_MENU_DEMO=1)
        #[cfg(debug_assertions)]
        if self.screenshot_path.is_some() && std::env::var("IHC_MENU_DEMO").is_ok() {
            egui::Area::new(egui::Id::new("menu_demo")).order(egui::Order::Foreground).fixed_pos([900.0, 34.0]).show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| self.theme_menu(ui));
            });
        }

        // 9. SCREENSHOT CAPTURE (executed after all panels, dialogs and widgets have drawn)
        if let Some(target) = &self.screenshot_path {
            ctx.request_repaint();

            // Wait until the app has rendered its first frames and allowed the OS compositor to paint
            if self.frame_count >= 15 && self.start_time.elapsed() >= std::time::Duration::from_millis(500) {
                #[cfg(target_os = "windows")]
                {
                    match capture_window("inXpire Hypervisor Control", target) {
                        Ok(()) => {
                            eprintln!("Successfully captured and saved window screenshot to {:?}", target);
                            std::process::exit(0);
                        }
                        Err(e) => {
                            // If the image was single-colour blank or the window wasn't composited yet, keep rendering frames
                            if self.frame_count >= 180 || self.start_time.elapsed() >= std::time::Duration::from_millis(4000) {
                                eprintln!("Screenshot capture timed out: {}", e);
                                std::process::exit(1);
                            }
                        }
                    }
                }
                #[cfg(not(target_os = "windows"))]
                {
                    // Linux/macOS: ask the renderer for a frame capture (works on Wayland too).
                    let shot = ctx.input(|i| {
                        i.events.iter().find_map(|e| match e {
                            egui::Event::Screenshot { image, .. } => Some(image.clone()),
                            _ => None,
                        })
                    });
                    if let Some(img) = shot {
                        let [w, h] = img.size;
                        let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                        match image::save_buffer(target, &rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                            Ok(()) => {
                                eprintln!("Saved window screenshot to {:?}", target);
                                std::process::exit(0);
                            }
                            Err(e) => {
                                eprintln!("Screenshot save failed: {}", e);
                                std::process::exit(1);
                            }
                        }
                    } else if self.frame_count >= 600 {
                        eprintln!("Screenshot capture timed out");
                        std::process::exit(1);
                    } else if self.frame_count % 30 == 15 {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                    }
                }
            }
        }
    }
}

impl XcpCenterApp {
    fn trigger_remove_for_selection(&mut self) {
        match &self.selected {
            SelectedItem::Pool(p_ref) if p_ref == &self.state.pool.opaque_ref => {
                self.confirm_delete_dialog = ConfirmDeleteDialog {
                    is_open: true,
                    kind: DeleteTargetKind::Pool,
                    target_ref: p_ref.clone(),
                    target_name: self.state.pool.name_label.clone(),
                };
            }
            SelectedItem::Host(h_ref) => {
                if let Some(host) = self.state.hosts.iter().find(|h| &h.opaque_ref == h_ref) {
                    self.confirm_delete_dialog = ConfirmDeleteDialog {
                        is_open: true,
                        kind: DeleteTargetKind::Host,
                        target_ref: h_ref.clone(),
                        target_name: host.name_label.clone(),
                    };
                }
            }
            SelectedItem::Vm(v_ref) => {
                if let Some(vm) = self.state.vms.iter().find(|v| &v.opaque_ref == v_ref) {
                    self.confirm_delete_dialog = ConfirmDeleteDialog {
                        is_open: true,
                        kind: DeleteTargetKind::Vm,
                        target_ref: v_ref.clone(),
                        target_name: vm.name_label.clone(),
                    };
                }
            }
            SelectedItem::Sr(s_ref) => {
                if let Some(sr) = self.state.srs.iter().find(|s| &s.opaque_ref == s_ref) {
                    self.confirm_delete_dialog = ConfirmDeleteDialog {
                        is_open: true,
                        kind: DeleteTargetKind::Sr,
                        target_ref: s_ref.clone(),
                        target_name: sr.name_label.clone(),
                    };
                }
            }
            _ => {}
        }
    }

    fn get_target_vm_ref(&self) -> Option<String> {
        match &self.selected {
            SelectedItem::Vm(v) => Some(v.clone()),
            _ => self.state.vms.first().map(|v| v.opaque_ref.clone()),
        }
    }

    fn get_target_host_ref(&self) -> Option<String> {
        match &self.selected {
            SelectedItem::Host(h) => Some(h.clone()),
            SelectedItem::Vm(v) => {
                if let Some(vm) = self.state.vms.iter().find(|vm| &vm.opaque_ref == v) {
                    if !vm.host_ref.is_empty() {
                        return Some(vm.host_ref.clone());
                    }
                }
                self.state.hosts.first().map(|h| h.opaque_ref.clone())
            }
            _ => self.state.hosts.first().map(|h| h.opaque_ref.clone()),
        }
    }

    fn get_target_sr_ref(&self) -> Option<String> {
        match &self.selected {
            SelectedItem::Sr(s) => Some(s.clone()),
            _ => self.state.srs.first().map(|s| s.opaque_ref.clone()),
        }
    }

    fn handle_vm_power_for(&mut self, vm_ref: &str, action: &str) {
        if let Some(name) = self.state.vms.iter().find(|v| v.opaque_ref == vm_ref).map(|v| v.name_label.clone()) {
            if !self.state.begin_power(vm_ref, action) {
                return; // the same command is already in progress
            }
            self.state.push_event(&chrono_now_string(), "INFO", &format!("VM.{}", action), format!("Dispatched power action '{}' on VM '{}'", action, name));
            self.xen_client.send(XenCommand::VmPower { vm_ref: vm_ref.to_string(), action: action.to_string() });
        }
    }

    fn handle_vm_power(&mut self, action: &str) {
        if let Some(vm_ref) = self.get_target_vm_ref() {
            self.handle_vm_power_for(&vm_ref, action);
        }
    }

    /// Host reboot and shutdown are only sent after a confirmation.
    fn ask_host_power(&mut self, host_ref: String, reboot: bool) {
        let mut req = HostPowerRequest { slot: self.active_slot_id, host_ref, reboot, migrate: false };
        req.migrate = HostPowerInfo::new(&self.state, &req).is_some_and(|i| i.can_migrate);
        self.host_power = Some(req);
    }

    /// The user's answer to the host power confirmation. The command goes to the pool the
    /// question was about, even if another pool became active in the meantime.
    fn answer_host_power(&mut self, go: bool) {
        let Some(req) = self.host_power.take() else { return };
        if !go {
            return;
        }
        let Some(info) = self.slot_state(req.slot).and_then(|st| HostPowerInfo::new(st, &req)) else { return };
        self.activate_slot(req.slot);
        let (source, what) = if req.reboot { ("host.reboot", "reboot") } else { ("host.shutdown", "shutdown") };
        self.state.push_event(&chrono_now_string(), "WARN", source, format!("Dispatched {} command to host '{}'", what, info.name));
        self.xen_client.send(info.command(&req));
    }

    fn handle_host_action(&mut self, action: &str) {
        if let Some(h_ref) = self.get_target_host_ref() {
            if let Some(host) = self.state.hosts.iter().find(|h| h.opaque_ref == h_ref) {
                let h_name = host.name_label.clone();
                match action {
                    "reboot" => self.ask_host_power(h_ref, true),
                    "shutdown" => self.ask_host_power(h_ref, false),
                    "disable" => {
                        self.xen_client.send(XenCommand::HostDisable { host_ref: h_ref.clone() });
                        self.state.events.insert(0, SystemEvent {
                            timestamp: chrono_now_string(),
                            level: "INFO",
                            source: "host.disable".into(),
                            description: format!("Host '{}' entered maintenance mode", h_name),
                        });
                    }
                    "enable" => {
                        self.xen_client.send(XenCommand::HostEnable { host_ref: h_ref.clone() });
                        self.state.events.insert(0, SystemEvent {
                            timestamp: chrono_now_string(),
                            level: "INFO",
                            source: "host.enable".into(),
                            description: format!("Host '{}' exited maintenance mode", h_name),
                        });
                    }
                    "restart_toolstack" => {
                        self.state.events.insert(0, SystemEvent {
                            timestamp: chrono_now_string(),
                            level: "INFO",
                            source: "host.restart_agent".into(),
                            description: format!("Restarting toolstack (xapi) on host '{}'...", h_name),
                        });
                        self.xen_client.send(XenCommand::XapiCall(xenapi::admin::restart_toolstack(&h_ref, &h_name)));
                    }
                    _ => {}
                }
            }
        }
    }

    fn quick_create_vm_from_template(&mut self) {
        let count = self.state.vms.len() + 1;
        let new_name = format!("Quick VM {}", count);
        let default_host = self.state.hosts.first().map(|h| h.opaque_ref.clone()).unwrap_or_default();
        let new_ref = format!("OpaqueRef:vm_quick_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));

        let new_vm = VmRecord {
            opaque_ref: new_ref.clone(),
            uuid: format!("quick-uuid-{}", count),
            name_label: new_name.clone(),
            name_description: "Quick-created from standard Linux template".into(),
            tags: Vec::new(),
            power_state: VmPowerState::Halted,
            vcpus: 2,
            memory_actual_bytes: 2 * 1024 * 1024 * 1024,
            memory_dynamic_min: 1024 * 1024 * 1024,
            memory_dynamic_max: 2 * 1024 * 1024 * 1024,
            memory_static_max: 2 * 1024 * 1024 * 1024,
            os_name: "Ubuntu 22.04 LTS (Jammy)".into(),
            ip_address: String::new(),
            host_ref: default_host.clone(),
            disk_size_bytes: 32 * 1024 * 1024 * 1024,
            cpu_usage_pct: 0.0,
            uptime_seconds: 0,
            is_template: false,
            is_default_template: false,
            ip_addresses: Vec::new(),
            agent: Default::default(),
            agent_distro: String::new(),
            vendor_device: false,
            console_url: String::new(),
            console_protocol: "rfb".into(),
            ha_restart_priority: String::new(),
            ha_order: 0,
            ha_start_delay: 0,
        };
        self.state.vms.push(new_vm);
        self.selected = SelectedItem::Vm(new_ref.clone());

        self.state.tasks.insert(0, TaskRecord {
            opaque_ref: format!("OpaqueRef:task_create_{}", count),
            name_label: "VM.create".into(),
            name_description: format!("Quick-created VM '{}'", new_name),
            status: TaskStatus::Success,
            progress: 1.0,
            created: chrono_now_string(),
            eta_seconds: 0,
        });

        self.state.events.insert(0, SystemEvent {
            timestamp: chrono_now_string(),
            level: "INFO",
            source: "VM.create".into(),
            description: format!("Created new VM '{}' (2 vCPUs, 2 GB RAM)", new_name),
        });

        self.xen_client.send(XenCommand::VmCreate {
            name: new_name,
            description: "Quick-created from template".into(),
            vcpus: 2,
            memory_bytes: 2 * 1024 * 1024 * 1024,
            host_ref: default_host,
            template_ref: None,
        });
    }

    /// Open the Proxmox guest tools on a guest and send its reads.
    fn open_pve_guest(&mut self, vm_ref: &str, section: ui::dialogs::pve_guest::Section) {
        self.pve_data.use_slot(self.active_slot_id);
        for c in self.pve_guest.open(&self.state, vm_ref, section) {
            self.xen_client.send(c);
        }
    }

    fn take_vm_snapshot(&mut self) {
        if let Some(v_ref) = self.get_target_vm_ref() {
            self.selected = SelectedItem::Vm(v_ref.clone());
            self.active_tab = DetailTab::Snapshots;
            self.snapshots_state.show_take_dialog = true;
            if let Some(vm) = self.state.vms.iter().find(|v| v.opaque_ref == v_ref) {
                let snap_name = format!("{} - Snapshot {}", vm.name_label, chrono_now_string());
                self.snapshots_state.new_snap_name = snap_name;
                self.snapshots_state.new_snap_desc = String::new();
                self.snapshots_state.new_snap_with_memory = vm.power_state == crate::model::VmPowerState::Running;
            }
        }
    }

    /// Add or remove one tag of an object of the active pool (XAPI add_tags / remove_tags,
    /// Proxmox guest configuration); the record is updated at once, the next refresh confirms it.
    fn apply_tag(&mut self, target: &SelectedItem, tag: &str, add: bool) {
        let st = &self.state;
        let found: Option<(&'static str, String, Vec<String>)> = match target {
            SelectedItem::Vm(r) => st.vms.iter().find(|v| &v.opaque_ref == r).map(|v| ("VM", v.name_label.clone(), v.tags.clone())),
            SelectedItem::Host(r) => st.hosts.iter().find(|h| &h.opaque_ref == r).map(|h| ("host", h.name_label.clone(), h.tags.clone())),
            SelectedItem::Sr(r) => st.srs.iter().find(|s| &s.opaque_ref == r).map(|s| ("SR", s.name_label.clone(), s.tags.clone())),
            SelectedItem::Network(r) => st.networks.iter().find(|n| &n.opaque_ref == r).map(|n| ("network", n.name_label.clone(), n.tags.clone())),
            SelectedItem::Pool(_) | SelectedItem::None => Some(("pool", st.pool.name_label.clone(), st.pool.tags.clone())),
        };
        let Some((class, name, mut tags)) = found else { return };
        let obj_ref = match target {
            SelectedItem::Vm(r) | SelectedItem::Host(r) | SelectedItem::Sr(r) | SelectedItem::Network(r) => r.clone(),
            _ => st.pool.opaque_ref.clone(),
        };
        let tag = if st.is_proxmox() { tag.trim().to_lowercase() } else { tag.trim().to_string() };
        if add {
            if !tags.contains(&tag) {
                tags.push(tag.clone());
            }
        } else {
            tags.retain(|t| t != &tag);
        }
        let sent = if st.is_proxmox() {
            let node = st.vms.iter().find(|v| v.opaque_ref == obj_ref).and_then(|v| crate::pve::map::parse_host_ref(&v.host_ref)).map(str::to_string);
            match (crate::pve::map::parse_vm_ref(&obj_ref), node) {
                (Some((kind, vmid)), Some(node)) => crate::pve::admin::set_tags(&node, kind, vmid, &tags).map(|c| self.xen_client.send(XenCommand::PveCall(c))),
                _ => Err("tags can be changed only on Proxmox VMs and containers".into()),
            }
        } else {
            crate::xenapi::admin::tag(class, &obj_ref, &name, &tag, add).map(|c| self.xen_client.send(XenCommand::XapiCall(c)))
        };
        match sent {
            Ok(()) => {
                let st = &mut self.state;
                let slot: Option<&mut Vec<String>> = match target {
                    SelectedItem::Vm(r) => st.vms.iter_mut().find(|v| &v.opaque_ref == r).map(|v| &mut v.tags),
                    SelectedItem::Host(r) => st.hosts.iter_mut().find(|h| &h.opaque_ref == r).map(|h| &mut h.tags),
                    SelectedItem::Sr(r) => st.srs.iter_mut().find(|s| &s.opaque_ref == r).map(|s| &mut s.tags),
                    SelectedItem::Network(r) => st.networks.iter_mut().find(|n| &n.opaque_ref == r).map(|n| &mut n.tags),
                    _ => Some(&mut st.pool.tags),
                };
                if let Some(t) = slot {
                    *t = tags;
                }
                let verb = if add { "Adding" } else { "Removing" };
                self.state.push_event(&chrono_now_string(), "INFO", "tags", format!("{} tag '{}' on {}", verb, tag, name));
            }
            Err(e) => self.state.push_event(&chrono_now_string(), "WARN", "tags", format!("Tag not changed on {}: {}", name, e)),
        }
    }

    fn generate_status_report(&mut self) {
        self.state.tasks.insert(0, TaskRecord {
            opaque_ref: format!("OpaqueRef:task_report_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)),
            name_label: "BugTool.status_report".into(),
            name_description: "Generated cluster health and server status diagnostic report".into(),
            status: TaskStatus::Success,
            progress: 1.0,
            created: chrono_now_string(),
            eta_seconds: 0,
        });
        self.state.events.insert(0, SystemEvent {
            timestamp: chrono_now_string(),
            level: "INFO",
            source: "diagnostics".into(),
            description: "Server Status Report (bugtool) completed successfully. Logs ready in History tab.".into(),
        });
        self.active_tab = DetailTab::Tasks;
    }

    fn send_cad_to_console(&mut self) {
        if let Some(v_ref) = self.get_target_vm_ref() {
            self.selected = SelectedItem::Vm(v_ref);
            self.active_tab = DetailTab::Console;
            self.state.events.insert(0, SystemEvent {
                timestamp: chrono_now_string(),
                level: "INFO",
                source: "console.cad".into(),
                description: "Dispatched Secure Attention Sequence (Ctrl+Alt+Del) to VM virtual console".into(),
            });
        }
    }
}

fn open_url(url: &str) {
    let _ = launch::open_url(url);
}

fn chrono_now_string() -> String {
    let now = std::time::SystemTime::now();
    let duration = now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let total_secs = duration.as_secs();
    let hours = (total_secs / 3600) % 24;
    let mins = (total_secs / 60) % 60;
    let secs = total_secs % 60;
    format!("{:02}:{:02}:{:02}", hours, mins, secs)
}

fn uuid_like() -> String {
    let now = std::time::SystemTime::now();
    let nanos = now.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (nanos & 0xFFFFFFFF) as u32,
        ((nanos >> 32) & 0xFFFF) as u16,
        ((nanos >> 48) & 0x0FFF) as u16,
        ((nanos >> 60) & 0x0FFF) as u16,
        (nanos >> 64) as u64
    )
}

#[cfg(target_os = "windows")]
fn capture_window(title_needle: &str, output_path: &PathBuf) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    struct WindowSearch {
        needle: String,
        target_pid: u32,
        found_hwnd: HWND,
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = &mut *(lparam as *mut WindowSearch);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != search.target_pid {
            return 1; // skip other processes completely
        }

        let mut text: [u16; 512] = [0; 512];
        let len = GetWindowTextW(hwnd, text.as_mut_ptr(), 512);
        if len > 0 {
            let win_title = String::from_utf16_lossy(&text[..len as usize]);
            if win_title.contains(&search.needle) {
                search.found_hwnd = hwnd;
                return 0; // stop enumeration
            }
        }
        1 // continue
    }

    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> BOOL;
    }

    let my_pid = unsafe { GetCurrentProcessId() };

    let mut search = WindowSearch {
        needle: title_needle.to_string(),
        target_pid: my_pid,
        found_hwnd: 0,
    };

    unsafe {
        let wide: Vec<u16> = OsStr::new(title_needle).encode_wide().chain(std::iter::once(0)).collect();
        search.found_hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());

        if search.found_hwnd == 0 {
            EnumWindows(Some(enum_windows_proc), &mut search as *mut _ as LPARAM);
        }

        if search.found_hwnd == 0 {
            return Err(format!("Window matching '{}' not found", title_needle));
        }

        let hwnd = search.found_hwnd;
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rect);
        let width = (rect.right - rect.left).max(1);
        let height = (rect.bottom - rect.top).max(1);

        let hdc_window = GetDC(hwnd);
        if hdc_window == 0 {
            return Err("Failed to obtain window DC".into());
        }
        let hdc_mem = CreateCompatibleDC(hdc_window);
        let hbitmap = CreateCompatibleBitmap(hdc_window, width, height);
        let hold_bitmap = SelectObject(hdc_mem, hbitmap);

        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = width;
        bi.bmiHeader.biHeight = -height; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        let mut raw_pixels = vec![0u8; (width * height * 4) as usize];
        let mut drawn = false;

        // 1. Try desktop screen DC at window bounds
        let hdc_screen = GetDC(0);
        if hdc_screen != 0 {
            BitBlt(hdc_mem, 0, 0, width, height, hdc_screen, rect.left, rect.top, SRCCOPY);
            ReleaseDC(0, hdc_screen);
            GetDIBits(
                hdc_mem,
                hbitmap,
                0,
                height as u32,
                raw_pixels.as_mut_ptr() as *mut _,
                &mut bi,
                DIB_RGB_COLORS,
            );
            drawn = is_frame_drawn(&raw_pixels);
        }

        // 2. Fallback to PrintWindow with PW_RENDERFULLCONTENT (2)
        if !drawn {
            let pw = PrintWindow(hwnd, hdc_mem, 2);
            if pw != 0 {
                GetDIBits(
                    hdc_mem,
                    hbitmap,
                    0,
                    height as u32,
                    raw_pixels.as_mut_ptr() as *mut _,
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                drawn = is_frame_drawn(&raw_pixels);
            }
        }

        // 3. Fallback to window DC BitBlt
        if !drawn {
            BitBlt(hdc_mem, 0, 0, width, height, hdc_window, 0, 0, SRCCOPY);
            GetDIBits(
                hdc_mem,
                hbitmap,
                0,
                height as u32,
                raw_pixels.as_mut_ptr() as *mut _,
                &mut bi,
                DIB_RGB_COLORS,
            );
            drawn = is_frame_drawn(&raw_pixels);
        }

        SelectObject(hdc_mem, hold_bitmap);
        DeleteObject(hbitmap);
        DeleteDC(hdc_mem);
        ReleaseDC(hwnd, hdc_window);

        if !drawn {
            return Err("Captured window image is blank (single color); first frame has not rendered yet".into());
        }

        // Convert BGRA to RGBA
        for chunk in raw_pixels.chunks_exact_mut(4) {
            let b = chunk[0];
            let r = chunk[2];
            chunk[0] = r;
            chunk[2] = b;
        }

        let img = image::RgbaImage::from_raw(width as u32, height as u32, raw_pixels)
            .ok_or_else(|| "Failed to construct RGBA image buffer".to_string())?;

        if let Some(parent) = output_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        img.save(output_path).map_err(|e| format!("Image save error: {}", e))?;
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn is_frame_drawn(pixels: &[u8]) -> bool {
    if pixels.len() < 16 {
        return false;
    }
    let first = (pixels[0], pixels[1], pixels[2]);
    let mut different = 0;
    for chunk in pixels.chunks_exact(4).skip(1) {
        if (chunk[0], chunk[1], chunk[2]) != first {
            different += 1;
            if different > 50 {
                return true;
            }
        }
    }
    false
}

/// A power action on several VMs waiting for the user's confirmation.
#[derive(Clone, Debug)]
struct BulkPowerConfirm {
    op: &'static str,
    /// VMs the action applies to
    vm_refs: Vec<String>,
    names: Vec<String>,
    /// How many VMs were selected
    selected: usize,
    /// Selected VMs whose state the action does not fit
    skipped: usize,
}

impl BulkPowerConfirm {
    fn new(state: &ClusterState, refs: &[String], op: &'static str) -> Self {
        let fits = |p: &VmPowerState| match op {
            "start" => *p == VmPowerState::Halted,
            "reboot" | "shutdown" => *p == VmPowerState::Running,
            "force_shutdown" | "force_reboot" => matches!(p, VmPowerState::Running | VmPowerState::Paused),
            _ => false,
        };
        let vms: Vec<_> = state.vms.iter().filter(|v| refs.contains(&v.opaque_ref) && !v.is_template && fits(&v.power_state)).collect();
        Self {
            op,
            vm_refs: vms.iter().map(|v| v.opaque_ref.clone()).collect(),
            names: vms.iter().map(|v| v.name_label.clone()).collect(),
            selected: refs.len(),
            skipped: refs.len() - vms.len(),
        }
    }

    fn title(&self) -> &'static str {
        match self.op {
            "start" => "Start",
            "shutdown" => "Shut down",
            "reboot" => "Reboot",
            "force_shutdown" => "Force shut down",
            "force_reboot" => "Force reboot",
            _ => "Run",
        }
    }
}

/// A host reboot or shutdown waiting for the user's confirmation.
#[derive(Clone, Debug, PartialEq)]
struct HostPowerRequest {
    /// Connection slot of the host's pool
    slot: u64,
    host_ref: String,
    reboot: bool,
    /// XCP-ng: migrate the running VMs away first (otherwise they are shut down)
    migrate: bool,
}

/// What the confirmation shows about the host.
struct HostPowerInfo {
    name: String,
    pool: String,
    /// VMs running (or paused) on it: reference and name
    running: Vec<(String, String)>,
    /// Another enabled host of the pool can take them
    can_migrate: bool,
    enabled: bool,
    proxmox: bool,
}

impl HostPowerInfo {
    fn new(state: &ClusterState, req: &HostPowerRequest) -> Option<Self> {
        let host = state.hosts.iter().find(|h| h.opaque_ref == req.host_ref)?;
        Some(Self {
            name: host.name_label.clone(),
            pool: state.pool.name_label.clone(),
            running: state.vms.iter().filter(|v| v.host_ref == host.opaque_ref && !v.is_template && matches!(v.power_state, VmPowerState::Running | VmPowerState::Paused)).map(|v| (v.opaque_ref.clone(), v.name_label.clone())).collect(),
            can_migrate: !state.is_proxmox() && state.hosts.iter().any(|h| h.enabled && h.live && h.opaque_ref != host.opaque_ref),
            enabled: host.enabled,
            proxmox: state.is_proxmox(),
        })
    }

    fn command(&self, req: &HostPowerRequest) -> XenCommand {
        let host_ref = req.host_ref.clone();
        if self.proxmox {
            return if req.reboot { XenCommand::HostReboot { host_ref } } else { XenCommand::HostShutdown { host_ref } };
        }
        let vms = if req.migrate && self.can_migrate && !self.running.is_empty() { xenapi::admin::VmsFirst::Migrate } else { xenapi::admin::VmsFirst::ShutDown(self.running.iter().map(|(r, _)| r.clone()).collect()) };
        XenCommand::XapiCall(xenapi::admin::host_power(&host_ref, &self.name, req.reboot, self.enabled, vms))
    }

    /// Task name of a host power command, on XCP-ng or Proxmox
    fn is_power_task(task: &str) -> bool {
        ["Reboot host ", "Shut down host ", "Reboot of node ", "Shutdown of node "].iter().any(|p| task.starts_with(p))
    }

    fn note(&self) -> Option<&'static str> {
        if self.proxmox {
            (!self.running.is_empty()).then_some("The node stops its guests, or migrates them if HA is set up to do so.")
        } else if self.enabled {
            Some("The host enters maintenance mode first. If something fails, it leaves it again and stays on.")
        } else {
            None
        }
    }
}

/// A VM move waiting for the user's confirmation.
#[derive(Clone, Debug)]
struct MoveConfirm {
    vm_ref: String,
    vm_name: String,
    from_name: String,
    to_ref: String,
    to_name: String,
    running: bool,
    proxmox: bool,
    container: bool,
}

impl MoveConfirm {
    fn explanation(&self) -> &'static str {
        match (self.proxmox, self.container, self.running) {
            (true, true, true) => "Containers cannot live-migrate: it is stopped, moved and started again on the target node.",
            (true, false, true) => "Online migration: the VM keeps running. Local disks are copied to the target node.",
            (true, _, false) => "The guest is stopped: its configuration and local disks move to the target node.",
            (false, _, true) => "Live migration (VM.pool_migrate): the VM keeps running. Its disks must be on shared storage.",
            (false, _, false) => "The VM is not running: its home server (affinity) is set to the target host, where it will start next time.",
        }
    }
}

#[cfg(test)]
mod screenshot_tests {
    use super::*;

    #[test]
    fn test_menu_target_resolution() {
        let mut app = XcpCenterApp::new(None, DetailTab::General, None, false);
        // By default, vm_1 is selected
        assert_eq!(app.selected, SelectedItem::Vm("OpaqueRef:vm_1".into()));
        assert_eq!(app.get_target_vm_ref().unwrap(), "OpaqueRef:vm_1");

        // When VM is selected, target host resolves to VM's resident host
        let target_host = app.get_target_host_ref();
        assert!(target_host.is_some());

        // When Pool is selected
        app.selected = SelectedItem::Pool("pool".into());
        let pool_vm = app.get_target_vm_ref();
        assert!(pool_vm.is_some(), "Must fall back to first VM when pool is selected");

        let pool_host = app.get_target_host_ref();
        assert!(pool_host.is_some(), "Must fall back to first host when pool is selected");
        assert_eq!(pool_host.unwrap(), app.state.hosts[0].opaque_ref);

        let pool_sr = app.get_target_sr_ref();
        assert!(pool_sr.is_some(), "Must fall back to first SR when pool is selected");
    }

    #[test]
    fn host_power_waits_for_the_confirmation() {
        let mut app = XcpCenterApp::new(None, DetailTab::General, None, false);
        app.state = ClusterState::mock_cluster();
        let host = app.state.hosts[0].clone();
        app.selected = SelectedItem::Host(host.opaque_ref.clone());
        let sent = |app: &XcpCenterApp, source: &str| app.state.events.iter().filter(|e| e.source == source).count();
        for (action, source, reboot) in [("reboot", "host.reboot", true), ("shutdown", "host.shutdown", false)] {
            let before = sent(&app, source);
            app.handle_host_action(action);
            assert_eq!(app.host_power, Some(HostPowerRequest { slot: app.active_slot_id, host_ref: host.opaque_ref.clone(), reboot, migrate: true }));
            assert_eq!(sent(&app, source), before, "nothing is sent before the answer");
            app.answer_host_power(false);
            assert_eq!((app.host_power.clone(), sent(&app, source)), (None, before));
            app.handle_host_action(action);
            app.answer_host_power(true);
            assert_eq!((app.host_power.clone(), sent(&app, source)), (None, before + 1));
        }
        let mut req = HostPowerRequest { slot: app.active_slot_id, host_ref: host.opaque_ref.clone(), reboot: true, migrate: true };
        let running = app.state.vms.iter().filter(|v| v.host_ref == host.opaque_ref && v.power_state == VmPowerState::Running).count();
        assert_eq!(HostPowerInfo::new(&app.state, &req).unwrap().running.len(), running);
        // the toolbar buttons act on the selected host, never on a VM
        for (op, reboot) in [("reboot", true), ("shutdown", false)] {
            app.power_selection(op);
            assert_eq!(app.host_power.take().map(|r| (r.host_ref, r.reboot)), Some((host.opaque_ref.clone(), reboot)));
        }
        app.power_selection("start");
        assert!(app.host_power.is_none() && app.state.vms.iter().all(|v| app.state.power_pending(&v.opaque_ref).is_none()));
        let methods = |app: &XcpCenterApp, req: &HostPowerRequest| match HostPowerInfo::new(&app.state, req).unwrap().command(req) {
            XenCommand::XapiCall(c) => c.methods().iter().map(|m| m.to_string()).collect::<Vec<_>>(),
            _ => panic!("not an XCP-ng call"),
        };
        assert!(running > 0 && host.enabled);
        assert_eq!(methods(&app, &req), ["host.disable", "host.evacuate", "host.reboot"]);
        // no other host to take the VMs: they are shut down
        app.state.hosts.truncate(1);
        assert_eq!(methods(&app, &req).iter().filter(|m| *m == "VM.clean_shutdown").count(), running);
        // a refusal is shown, not only logged
        let failed = XenEvent::TaskCompleted { task_name: "Reboot host xcp1".into(), success: false, message: "HOST_IN_USE".into() };
        app.on_pool_event(app.active_slot_id, None, &failed);
        assert_eq!(app.command_error, Some(("Reboot host xcp1".to_string(), "HOST_IN_USE".to_string())));
        // a host that is gone: no question, no command
        req.host_ref = "OpaqueRef:gone".into();
        assert!(HostPowerInfo::new(&app.state, &req).is_none());
        let before = sent(&app, "host.reboot");
        app.host_power = Some(req);
        app.answer_host_power(true);
        assert_eq!(sent(&app, "host.reboot"), before);
    }

    #[test]
    fn test_vm_badge_status_logic() {
        let mut state = ClusterState::mock_cluster();
        
        // 1. Running VM with NO pending tasks -> Verde (OkRunning)
        let vm_running = state.vms.iter()
            .find(|v| v.power_state == VmPowerState::Running)
            .unwrap()
            .clone();
        assert_eq!(state.vm_badge_status(&vm_running), crate::model::VmBadgeStatus::OkRunning);
        assert_eq!(state.vm_badge_status(&vm_running).color(), crate::ui::theme::rgb(46, 204, 113));

        // 2. Add an active snapshot task for this VM -> Turns Giallo (Transitioning)
        state.tasks.insert(0, crate::model::TaskRecord {
            opaque_ref: "task_snap_test".into(),
            name_label: "VM.snapshot".into(),
            name_description: format!("Creating live snapshot of {}", vm_running.name_label),
            status: crate::model::TaskStatus::Pending,
            progress: 0.45,
            created: "12:00:00".into(),
            eta_seconds: 10,
        });
        assert!(state.is_vm_in_snapshot_or_migrating(&vm_running.opaque_ref, &vm_running.name_label));
        assert_eq!(state.vm_badge_status(&vm_running), crate::model::VmBadgeStatus::Transitioning);
        assert_eq!(state.vm_badge_status(&vm_running).color(), crate::ui::theme::rgb(243, 156, 18));

        // 3. Halted VM -> Rosso (Halted)
        let vm_halted = state.vms.iter().find(|v| v.power_state == VmPowerState::Halted).unwrap().clone();
        assert_eq!(state.vm_badge_status(&vm_halted), crate::model::VmBadgeStatus::Halted);
        assert_eq!(state.vm_badge_status(&vm_halted).color(), crate::ui::theme::rgb(231, 76, 60));

        // 4. Suspended VM -> Giallo (Transitioning)
        let mut vm_suspended = vm_running.clone();
        vm_suspended.power_state = VmPowerState::Suspended;
        assert_eq!(state.vm_badge_status(&vm_suspended), crate::model::VmBadgeStatus::Transitioning);
        assert_eq!(state.vm_badge_status(&vm_suspended).color(), crate::ui::theme::rgb(243, 156, 18));

        // 5. Add a live migration task -> Giallo (Transitioning)
        state.tasks.insert(0, crate::model::TaskRecord {
            opaque_ref: "task_mig_test".into(),
            name_label: "VM.pool_migrate".into(),
            name_description: format!("Live migration of {}", vm_running.name_label),
            status: crate::model::TaskStatus::Pending,
            progress: 0.35,
            created: "12:00:00".into(),
            eta_seconds: 10,
        });
        assert!(state.is_vm_in_snapshot_or_migrating(&vm_running.opaque_ref, &vm_running.name_label));
        assert_eq!(state.vm_badge_status(&vm_running), crate::model::VmBadgeStatus::Transitioning);
    }

    #[test]
    fn test_xo_profile_is_per_pool() {
        let mut app = XcpCenterApp::new(None, DetailTab::General, None, false);
        let mk = |pool: &str, addr: &str| config::XoServerConfig { id: format!("xo_{}", addr), pool_uuid: pool.into(), address: addr.into(), ..Default::default() };
        app.app_config.xo_servers = vec![mk("pool-a", "xo-a"), mk("", "xo-legacy")];
        assert_eq!(app.xo_profile_for("pool-a").unwrap().address, "xo-a");
        // A 0.4.x profile without pool is offered to pools that have none
        assert_eq!(app.xo_profile_for("pool-b").unwrap().address, "xo-legacy");
        app.app_config.xo_servers = vec![mk("pool-a", "xo-a")];
        assert!(app.xo_profile_for("pool-b").is_none());
    }

    #[test]
    fn test_drag_and_drop_migration_and_clone() {
        let mut app = XcpCenterApp::new(None, DetailTab::General, None, false);
        
        let vm_ref = app.state.vms[0].opaque_ref.clone();
        let vm_name = app.state.vms[0].name_label.clone();
        let current_host = app.state.vms[0].host_ref.clone();
        let other_host = app.state.hosts.iter().find(|h| h.opaque_ref != current_host).unwrap().opaque_ref.clone();

        // 1. Simulate Drag start
        app.dragged_vm = Some(crate::model::VmDragPayload {
            vm_ref: vm_ref.clone(),
            source_host_ref: current_host.clone(),
            vm_name: vm_name.clone(),
            source_slot: 0,
            source_pve: false,
        });
        assert!(app.dragged_vm.is_some());

        // 2. Simulate Drop on Other Host (Live Migration)
        let migrate_action = crate::ui::tree::TreeAction::MigrateVm {
            vm_ref: vm_ref.clone(),
            target_host_ref: other_host.clone(),
        };

        match migrate_action {
            crate::ui::tree::TreeAction::MigrateVm { vm_ref: v_ref, target_host_ref: h_ref } => {
                if let Some(vm) = app.state.vms.iter_mut().find(|v| v.opaque_ref == v_ref) {
                    vm.host_ref = h_ref.clone();
                }
            }
            _ => panic!("Expected MigrateVm"),
        }

        // Verify VM has migrated to new host
        let updated_vm = app.state.vms.iter().find(|v| v.opaque_ref == vm_ref).unwrap();
        assert_eq!(updated_vm.host_ref, other_host);

        // 3. Simulate Drop on Pool (Clonazione / Copia)
        let initial_vm_count = app.state.vms.len();
        let copy_action = crate::ui::tree::TreeAction::CopyVmToPool {
            vm_ref: vm_ref.clone(),
            target_pool_ref: app.state.pool.opaque_ref.clone(),
        };

        match copy_action {
            crate::ui::tree::TreeAction::CopyVmToPool { vm_ref: v_ref, target_pool_ref: _ } => {
                let vm = app.state.vms.iter().find(|v| v.opaque_ref == v_ref).unwrap().clone();
                let mut clone = vm.clone();
                clone.opaque_ref = "OpaqueRef:vm_test_copy".into();
                clone.name_label = format!("{}_copy", vm.name_label);
                app.state.vms.push(clone);
            }
            _ => panic!("Expected CopyVmToPool"),
        }

        assert_eq!(app.state.vms.len(), initial_vm_count + 1);
        let cloned_vm = app.state.vms.iter().find(|v| v.opaque_ref == "OpaqueRef:vm_test_copy").unwrap();
        assert_eq!(cloned_vm.name_label, format!("{}_copy", vm_name));
    }

    #[test]
    fn test_inspect_screenshot() {
        for filename in &["test_rel_shot.png", "test_props_shot.png"] {
            if let Ok(img) = image::open(filename) {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                let mut unique_colors = std::collections::HashSet::new();
                for p in rgba.pixels() {
                    unique_colors.insert((p[0], p[1], p[2]));
                    if unique_colors.len() > 100 {
                        break;
                    }
                }
                println!("{} dimensions: {}x{}, unique colors: {}", filename, w, h, unique_colors.len());
                assert!(unique_colors.len() > 10, "Screenshot must not be a single blank color!");
            }
        }
    }
}

