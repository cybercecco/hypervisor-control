#![allow(dead_code)]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VmPowerState {
    Running,
    Halted,
    Suspended,
    Paused,
}

impl VmPowerState {
    pub fn as_str(&self) -> &'static str {
        match self {
            VmPowerState::Running => "Running",
            VmPowerState::Halted => "Halted",
            VmPowerState::Suspended => "Suspended",
            VmPowerState::Paused => "Paused",
        }
    }
}

impl std::fmt::Display for VmPowerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Agent of the virtualization inside a guest (XCP-ng guest tools, QEMU guest agent).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum GuestAgent {
    /// Not known: VM not running, container, no answer yet
    #[default]
    Unknown,
    /// Answering (version, if reported)
    Running(String),
    /// XCP-ng: the VM runs and reports no agent
    Missing,
    /// Proxmox: enabled in the VM options, but not answering
    NoAnswer,
    /// Proxmox: turned off in the VM options
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmRecord {
    #[serde(default)]
    pub agent: GuestAgent,
    /// Proxmox: distribution seen by the agent ("debian:12"), empty when not known
    #[serde(default)]
    pub agent_distro: String,
    /// XCP-ng: Windows Update provides the Citrix drivers
    #[serde(default)]
    pub vendor_device: bool,
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    /// Free-form labels (XAPI `tags`, Proxmox guest `tags`)
    #[serde(default)]
    pub tags: Vec<String>,
    pub power_state: VmPowerState,
    pub vcpus: u32,
    pub memory_actual_bytes: u64,
    pub memory_dynamic_min: u64,
    pub memory_dynamic_max: u64,
    pub memory_static_max: u64,
    pub os_name: String,
    pub ip_address: String,
    /// Every guest IP the tools report, NIC order (Remote Desktop picks the one answering)
    #[serde(default)]
    pub ip_addresses: Vec<String>,
    pub host_ref: String,
    pub disk_size_bytes: u64,
    pub cpu_usage_pct: f32,
    pub uptime_seconds: u64,
    pub is_template: bool,
    /// Built-in XAPI template (no disks of its own; VM.provision creates
    /// them). Custom templates made from a VM or a snapshot are false.
    #[serde(default)]
    pub is_default_template: bool,
    pub console_url: String,
    pub console_protocol: String,
    /// HA restart priority: "restart", "best-effort" or "" (do not restart)
    pub ha_restart_priority: String,
    /// HA start order (lower starts first)
    pub ha_order: i64,
    /// Seconds to wait after starting this VM before starting the next group
    pub ha_start_delay: i64,
}

impl VmRecord {
    /// Proxmox LXC container (shown like a VM, but it has no BIOS console, CD drive or memory ballooning).
    pub fn is_container(&self) -> bool {
        self.opaque_ref.starts_with("pve:lxc:")
    }
}

fn on() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    /// Free-form labels (XAPI `tags`, Proxmox guest `tags`)
    #[serde(default)]
    pub tags: Vec<String>,
    pub address: String,
    pub version: String,
    pub is_master: bool,
    /// False in maintenance mode (and while it is off)
    pub enabled: bool,
    /// Powered on and answering, as far as the pool master / cluster knows
    #[serde(default = "on")]
    pub live: bool,
    pub cpu_count: u32,
    pub cpu_model: String,
    pub cpu_speed_mhz: u32,
    pub memory_total_bytes: u64,
    pub memory_free_bytes: u64,
    pub cpu_usage_pct: f32,
    /// Control domain (dom0) of this host: VM ref and RFB console location
    #[serde(default)]
    pub dom0_ref: String,
    #[serde(default)]
    pub dom0_console_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SrRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    /// Free-form labels (XAPI `tags`, Proxmox guest `tags`)
    #[serde(default)]
    pub tags: Vec<String>,
    pub sr_type: String,
    pub physical_size_bytes: u64,
    pub physical_utilisation_bytes: u64,
    pub shared: bool,
    pub location: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    /// Free-form labels (XAPI `tags`, Proxmox guest `tags`)
    #[serde(default)]
    pub tags: Vec<String>,
    pub bridge: String,
    pub mtu: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PifRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub device: String,
    pub mac: String,
    pub ip: String,
    pub netmask: String,
    pub gateway: String,
    pub dns: String,
    pub carrier: bool,
    pub speed_mbps: u32,
    pub duplex: bool,
    pub mtu: u32,
    pub vlan: i32,
    pub management: bool,
    pub host_ref: String,
    pub network_ref: String,
}

impl PifRecord {
    /// "1 Gbps, full duplex", "2.5 Gbps, half duplex", "No link"... (speed 0 = not reported)
    pub fn link_label(&self) -> String {
        if !self.carrier {
            return "No link".into();
        }
        if self.speed_mbps == 0 {
            return "Link up (speed not reported)".into();
        }
        format!("{}, {} duplex", Self::speed_text(self.speed_mbps), if self.duplex { "full" } else { "half" })
    }

    /// 100 -> "100 Mbps", 1000 -> "1 Gbps", 2500 -> "2.5 Gbps", 0 -> "unknown"
    pub fn speed_text(mbps: u32) -> String {
        match mbps {
            0 => "unknown".into(),
            m if m >= 1000 && m % 1000 == 0 => format!("{} Gbps", m / 1000),
            m if m >= 1000 => format!("{:.1} Gbps", m as f64 / 1000.0),
            m => format!("{} Mbps", m),
        }
    }
}

impl TaskRecord {
    /// Start time (Unix seconds): XAPI datetime ("20261202T10:51:11Z") or Unix seconds (Proxmox).
    pub fn created_unix(&self) -> Option<i64> {
        let c = self.created.trim();
        if !c.is_empty() && c.chars().all(|ch| ch.is_ascii_digit()) {
            return c.parse().ok();
        }
        crate::xenapi::parse_xapi_datetime(c)
    }

    /// Seconds left, estimated like Xen Orchestra does: elapsed * (1 - progress) / progress.
    pub fn eta_from(&self, now: i64) -> Option<u64> {
        task_eta(self.created_unix()?, now, self.progress)
    }
}

/// None until the task has made some progress (or with a clock in the past).
pub fn task_eta(started: i64, now: i64, progress: f32) -> Option<u64> {
    let elapsed = now - started;
    if elapsed <= 0 || !(0.01..1.0).contains(&progress) {
        return None;
    }
    Some((elapsed as f64 * (1.0 - progress as f64) / progress as f64).round() as u64)
}

/// 45 -> "45 seconds", 1020 -> "17 minutes", 7300 -> "2 hours"
pub fn human_duration(secs: u64) -> String {
    let unit = |n: u64, u: &str| format!("{} {}{}", n, u, if n == 1 { "" } else { "s" });
    match secs {
        s if s < 60 => unit(s, "second"),
        s if s < 3600 => unit((s + 30) / 60, "minute"),
        s if s < 86400 => unit((s + 1800) / 3600, "hour"),
        s => unit((s + 43200) / 86400, "day"),
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VifRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub device: String,
    pub mac: String,
    pub mtu: u32,
    pub currently_attached: bool,
    pub ip_address: String,
    pub qos_rate: String,
    pub vm_ref: String,
    pub network_ref: String,
    /// Proxmox: VLAN tag of the NIC (0 = untagged). XCP-ng puts VLANs on the network.
    #[serde(default)]
    pub vlan: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VbdRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub vm_ref: String,
    pub vdi_ref: String,
    pub userdevice: String,
    pub device: String,
    pub bootable: bool,
    pub mode: String, // "RW" or "RO"
    pub vbd_type: String, // "Disk" or "CD"
    pub currently_attached: bool,
    pub empty: bool,
    pub qos_rate: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VdiRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    pub sr_ref: String,
    pub virtual_size_bytes: u64,
    pub physical_utilisation_bytes: u64,
    pub vdi_type: String, // "user", "system", "cbt"
    pub read_only: bool,
    pub sharable: bool,
    pub is_a_snapshot: bool,
    pub location: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PbdRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub host_ref: String,
    pub sr_ref: String,
    pub device_config: std::collections::HashMap<String, String>,
    pub currently_attached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    Pending,
    Success,
    Failure,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub opaque_ref: String,
    pub name_label: String,
    pub name_description: String,
    pub status: TaskStatus,
    pub progress: f32, // 0.0 to 1.0
    pub created: String,
    pub eta_seconds: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoolRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    /// Free-form labels (XAPI `tags`, Proxmox guest `tags`)
    #[serde(default)]
    pub tags: Vec<String>,
    pub master_host_ref: String,
    pub default_sr_ref: String,
    pub ha_enabled: bool,
    pub ha_host_failures_to_tolerate: i64,
    pub ha_plan_exists_for: i64,
    pub ha_overcommitted: bool,
    /// VDI refs of the HA heartbeat statefiles
    pub ha_statefiles: Vec<String>,
    /// "" = XCP-ng / XenServer (XAPI), "proxmox" = Proxmox VE
    #[serde(default)]
    pub backend: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectedItem {
    None,
    Pool(String),
    Host(String),
    Vm(String),
    Sr(String),
    Network(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapshotType {
    DiskOnly,
    DiskAndMemory,
}

impl SnapshotType {
    pub fn as_str(&self) -> &'static str {
        match self {
            SnapshotType::DiskOnly => "Disk-only snapshot",
            SnapshotType::DiskAndMemory => "Disk and memory checkpoint",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotRecord {
    pub opaque_ref: String,
    pub uuid: String,
    pub name_label: String,
    pub name_description: String,
    pub vm_ref: String,
    pub snapshot_time: String,
    pub snapshot_type: SnapshotType,
    pub size_bytes: u64,
    pub is_current: bool,
    pub parent_snapshot_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VmDragPayload {
    pub vm_ref: String,
    pub source_host_ref: String,
    pub vm_name: String,
    /// Connection slot (pool) the VM belongs to
    pub source_slot: u64,
    /// The source pool is a Proxmox VE cluster
    pub source_pve: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VmBadgeStatus {
    OkRunning,     // Verde (Green)
    Transitioning, // Giallo (Yellow) - in snapshot, migrazione, suspended, paused
    Halted,        // Rosso (Red) - spenta
}

impl VmBadgeStatus {
    pub fn color(&self) -> egui::Color32 {
        match self {
            VmBadgeStatus::OkRunning => crate::ui::theme::dot(46, 204, 113),   // Vivid green
            VmBadgeStatus::Transitioning => crate::ui::theme::dot(243, 156, 18), // Amber / Yellow
            VmBadgeStatus::Halted => crate::ui::theme::dot(231, 76, 60),       // Vivid red
        }
    }

    pub fn label_it(&self) -> &'static str {
        match self {
            VmBadgeStatus::OkRunning => "OK / Attiva (Bollino Verde)",
            VmBadgeStatus::Transitioning => "In snapshot / migrazione (Bollino Giallo)",
            VmBadgeStatus::Halted => "Spenta / Off (Bollino Rosso)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SystemEvent {
    pub timestamp: String,
    pub level: &'static str,
    pub source: String,
    pub description: String,
}

/// How far a power command of the user got.
#[derive(Debug, Clone, PartialEq)]
pub enum PowerStage {
    /// Handed to the pool's worker
    Sent,
    /// The server took it (a task exists)
    Accepted,
    /// The server finished it; the new state is not in the records yet
    Done,
    Failed(String),
}

/// A power command given to a VM, tracked until its result shows in the records.
#[derive(Debug, Clone)]
pub struct PowerOp {
    pub action: String,
    pub stage: PowerStage,
    pub since: std::time::Instant,
    /// When `stage` last changed
    pub changed: std::time::Instant,
}

impl PowerOp {
    /// After `Done`, how long to wait for the expected state
    const DONE_GRACE_SECS: u64 = 30;
    /// How long a failure stays on screen
    const FAILED_SHOWN_SECS: u64 = 60;

    pub fn is_pending(&self) -> bool {
        !matches!(self.stage, PowerStage::Failed(_))
    }

    pub fn verb(&self) -> &'static str {
        match self.action.as_str() {
            "start" => "Starting",
            "shutdown" => "Shutting down",
            "force_shutdown" => "Forcing shutdown",
            "reboot" => "Rebooting",
            "force_reboot" => "Forcing reboot",
            "suspend" => "Suspending",
            "resume" => "Resuming",
            _ => "Working",
        }
    }

    /// One line: what was asked and how far it is.
    pub fn describe(&self) -> String {
        let secs = self.since.elapsed().as_secs();
        match &self.stage {
            PowerStage::Sent => format!("{}: command sent, waiting for the server ({} s)", self.verb(), secs),
            PowerStage::Accepted => format!("{}: command accepted by the server, in progress ({} s)", self.verb(), secs),
            PowerStage::Done => format!("{}: completed, reading the new state", self.verb()),
            PowerStage::Failed(e) => format!("{} failed: {}", self.verb(), e),
        }
    }

    /// The state the VM is in once the action is over (None: only the server's answer tells).
    fn reached(&self, vm_ref: &str, state: VmPowerState) -> Option<bool> {
        match self.action.as_str() {
            "start" => Some(state == VmPowerState::Running),
            "shutdown" | "force_shutdown" => Some(state == VmPowerState::Halted),
            // Proxmox reports a suspended guest as running
            "suspend" | "resume" if vm_ref.starts_with("pve:") => None,
            "suspend" => Some(matches!(state, VmPowerState::Suspended | VmPowerState::Paused)),
            "resume" => Some(state == VmPowerState::Running),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClusterState {
    /// Power commands in progress (or just failed), by VM ref
    pub power_ops: std::collections::HashMap<String, PowerOp>,
    pub pool: PoolRecord,
    pub hosts: Vec<HostRecord>,
    pub vms: Vec<VmRecord>,
    pub srs: Vec<SrRecord>,
    pub networks: Vec<NetworkRecord>,
    pub pifs: Vec<PifRecord>,
    pub vifs: Vec<VifRecord>,
    pub vbds: Vec<VbdRecord>,
    pub vdis: Vec<VdiRecord>,
    pub pbds: Vec<PbdRecord>,
    pub tasks: Vec<TaskRecord>,
    pub events: Vec<SystemEvent>,
    pub snapshots: Vec<SnapshotRecord>,
    pub connected: bool,
    pub connection_address: String,
    pub session_id: String,
    pub is_slave_redirected: bool,
    pub redirect_master_ip: Option<String>,
    /// JSON-RPC endpoint of the pool master ("" for demo data / not connected)
    pub api_url: String,
    /// True while showing the built-in demo data instead of a real pool
    pub is_demo: bool,
    /// Proxmox-only data (backups, ISOs, templates, HA); empty for XCP-ng pools
    pub pve: crate::pve::Extra,
    /// Set while the connected pool / cluster does not answer (why); the worker keeps retrying
    pub link_lost: Option<String>,
    /// Set when the server refused the login of an open session (why); no more attempts
    pub login_refused: Option<String>,
}

impl Default for ClusterState {
    fn default() -> Self {
        Self::no_pool()
    }
}

impl ClusterState {
    pub fn is_vm_in_snapshot_or_migrating(&self, vm_ref: &str, vm_name: &str) -> bool {
        let name_lower = vm_name.to_lowercase();
        self.tasks.iter().any(|t| {
            if t.status != TaskStatus::Pending {
                return false;
            }
            let label_lower = t.name_label.to_lowercase();
            let desc_lower = t.name_description.to_lowercase();
            let is_transition_type = label_lower.contains("snapshot")
                || label_lower.contains("checkpoint")
                || label_lower.contains("migrate")
                || desc_lower.contains("snapshot")
                || desc_lower.contains("checkpoint")
                || desc_lower.contains("migrat");

            let matches_this_vm = desc_lower.contains(&name_lower) || t.name_description.contains(vm_ref);

            is_transition_type && matches_this_vm
        })
    }

    /// The user gave a power command. False when the same one is already in progress.
    pub fn begin_power(&mut self, vm_ref: &str, action: &str) -> bool {
        if self.power_pending(vm_ref).is_some_and(|o| o.action == action) {
            return false;
        }
        let now = std::time::Instant::now();
        self.power_ops.insert(vm_ref.to_string(), PowerOp { action: action.to_string(), stage: PowerStage::Sent, since: now, changed: now });
        true
    }

    pub fn power_pending(&self, vm_ref: &str) -> Option<&PowerOp> {
        self.power_ops.get(vm_ref).filter(|o| o.is_pending())
    }

    /// Worker's answer. One for an action replaced meanwhile (a clean shutdown
    /// overtaken by a forced one) is ignored.
    fn power_progress(&mut self, vm_ref: &str, action: &str, stage: &PowerStage) {
        let Some(op) = self.power_ops.get_mut(vm_ref).filter(|o| o.action == action) else { return };
        let over = *stage == PowerStage::Done && op.reached(vm_ref, VmPowerState::Running).is_none();
        op.stage = stage.clone();
        op.changed = std::time::Instant::now();
        if over {
            self.power_ops.remove(vm_ref);
        }
    }

    /// Forget the commands whose result is in the records.
    fn settle_power(&mut self) {
        let vms = &self.vms;
        self.power_ops.retain(|r, op| {
            let Some(vm) = vms.iter().find(|v| &v.opaque_ref == r) else { return false };
            if op.reached(r, vm.power_state) == Some(true) {
                return false;
            }
            let age = op.changed.elapsed().as_secs();
            match op.stage {
                PowerStage::Done => age < PowerOp::DONE_GRACE_SECS,
                PowerStage::Failed(_) => age < PowerOp::FAILED_SHOWN_SECS,
                _ => true,
            }
        });
    }

    pub fn vm_badge_status(&self, vm: &VmRecord) -> VmBadgeStatus {
        if self.is_vm_in_snapshot_or_migrating(&vm.opaque_ref, &vm.name_label)
            || vm.power_state == VmPowerState::Suspended
            || vm.power_state == VmPowerState::Paused
        {
            VmBadgeStatus::Transitioning
        } else if vm.power_state == VmPowerState::Running {
            VmBadgeStatus::OkRunning
        } else {
            VmBadgeStatus::Halted
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn mock_cluster() -> Self {
        let pool = PoolRecord {
            opaque_ref: "OpaqueRef:pool_1".into(),
            uuid: "a1b2c3d4-e5f6-7890-abcd-ef1234567890".into(),
            name_label: "inXpire Cloud Pool".into(),
            name_description: "Primary Virtualization Cluster (High Availability)".into(),
            tags: Vec::new(),
            master_host_ref: "OpaqueRef:host_1".into(),
            default_sr_ref: "OpaqueRef:sr_2".into(),
            ha_enabled: false,
            ha_host_failures_to_tolerate: 0,
            ha_plan_exists_for: 0,
            ha_overcommitted: false,
            ha_statefiles: Vec::new(),
            backend: String::new(),
        };

        let hosts = vec![
            HostRecord {
                live: true,
                opaque_ref: "OpaqueRef:host_1".into(),
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                name_label: "host-01".into(),
                name_description: "Supermicro Server - Pool Coordinator".into(),
                tags: Vec::new(),
                address: "192.0.2.101".into(),
                version: "XCP-ng 8.3.0 (xen 4.17.4)".into(),
                is_master: true,
                enabled: true,
                cpu_count: 32,
                cpu_model: "Intel(R) Xeon(R) Gold 6244 CPU @ 3.60GHz".into(),
                cpu_speed_mhz: 3600,
                memory_total_bytes: 274877906944, // 256 GB
                memory_free_bytes: 146028888064,  // 136 GB
                cpu_usage_pct: 28.5,
                dom0_ref: String::new(),
                dom0_console_url: String::new(),
            },
            HostRecord {
                live: true,
                opaque_ref: "OpaqueRef:host_2".into(),
                uuid: "22222222-3333-4444-5555-666666666666".into(),
                name_label: "host-02".into(),
                name_description: "Supermicro Compute Node".into(),
                tags: Vec::new(),
                address: "192.0.2.102".into(),
                version: "XCP-ng 8.3.0 (xen 4.17.4)".into(),
                is_master: false,
                enabled: true,
                cpu_count: 32,
                cpu_model: "Intel(R) Xeon(R) Gold 6244 CPU @ 3.60GHz".into(),
                cpu_speed_mhz: 3600,
                memory_total_bytes: 274877906944, // 256 GB
                memory_free_bytes: 197568495616,  // 184 GB
                cpu_usage_pct: 19.2,
                dom0_ref: String::new(),
                dom0_console_url: String::new(),
            },
            HostRecord {
                live: true,
                opaque_ref: "OpaqueRef:host_3".into(),
                uuid: "33333333-4444-5555-6666-777777777777".into(),
                name_label: "host-03".into(),
                name_description: "Supermicro Compute Node".into(),
                tags: Vec::new(),
                address: "192.0.2.103".into(),
                version: "XCP-ng 8.3.0 (xen 4.17.4)".into(),
                is_master: false,
                enabled: true,
                cpu_count: 32,
                cpu_model: "Intel(R) Xeon(R) Gold 6244 CPU @ 3.60GHz".into(),
                cpu_speed_mhz: 3600,
                memory_total_bytes: 274877906944, // 256 GB
                memory_free_bytes: 210123456789,
                cpu_usage_pct: 14.5,
                dom0_ref: String::new(),
                dom0_console_url: String::new(),
            },
        ];

        let vms = vec![
            VmRecord {
                opaque_ref: "OpaqueRef:vm_1".into(),
                uuid: "a001-0001-0001-0001".into(),
                name_label: "docker-node-01".into(),
                name_description: "Docker Swarm Worker & Application Container Host".into(),
                tags: Vec::new(),
                power_state: VmPowerState::Running,
                vcpus: 4,
                memory_actual_bytes: 8589934592, // 8 GB
                memory_dynamic_min: 4294967296,
                memory_dynamic_max: 8589934592,
                memory_static_max: 17179869184,
                os_name: "Debian GNU/Linux 13 (trixie)".into(),
                ip_address: "192.0.2.155".into(),
                host_ref: "OpaqueRef:host_1".into(),
                disk_size_bytes: 64424509440, // 60 GB
                cpu_usage_pct: 34.2,
                uptime_seconds: 1843200, // 21 days
                is_template: false,
                is_default_template: false,
                ip_addresses: Vec::new(),
                agent: Default::default(),
                agent_distro: String::new(),
                vendor_device: false,
                console_url: "https://192.0.2.101/console?uuid=a001-0001-0001-0001".into(),
                console_protocol: "rfb".into(),
                ha_restart_priority: String::new(),
                ha_order: 0,
                ha_start_delay: 0,
            },
            VmRecord {
                opaque_ref: "OpaqueRef:vm_2".into(),
                uuid: "a002-0002-0002-0002".into(),
                name_label: "web-frontend-01".into(),
                name_description: "Automated Maintenance & Scrubbing Daemon".into(),
                tags: Vec::new(),
                power_state: VmPowerState::Running,
                vcpus: 2,
                memory_actual_bytes: 4294967296,
                memory_dynamic_min: 2147483648,
                memory_dynamic_max: 4294967296,
                memory_static_max: 8589934592,
                os_name: "Debian GNU/Linux 12 (bookworm)".into(),
                ip_address: "192.0.2.160".into(),
                host_ref: "OpaqueRef:host_1".into(),
                disk_size_bytes: 32212254720,
                cpu_usage_pct: 8.5,
                uptime_seconds: 3024000,
                is_template: false,
                is_default_template: false,
                ip_addresses: Vec::new(),
                agent: Default::default(),
                agent_distro: String::new(),
                vendor_device: false,
                console_url: "https://192.0.2.101/console?uuid=a002-0002-0002-0002".into(),
                console_protocol: "rfb".into(),
                ha_restart_priority: String::new(),
                ha_order: 0,
                ha_start_delay: 0,
            },
            VmRecord {
                opaque_ref: "OpaqueRef:vm_3".into(),
                uuid: "a003-0003-0003-0003".into(),
                name_label: "win-dc-01".into(),
                name_description: "Active Directory Domain Controller Primary".into(),
                tags: Vec::new(),
                power_state: VmPowerState::Running,
                vcpus: 4,
                memory_actual_bytes: 17179869184, // 16 GB
                memory_dynamic_min: 8589934592,
                memory_dynamic_max: 17179869184,
                memory_static_max: 34359738368,
                os_name: "Microsoft Windows Server 2022 Datacenter".into(),
                ip_address: "192.0.2.110".into(),
                host_ref: "OpaqueRef:host_2".into(),
                disk_size_bytes: 128849018880, // 120 GB
                cpu_usage_pct: 12.1,
                uptime_seconds: 1209600,
                is_template: false,
                is_default_template: false,
                ip_addresses: Vec::new(),
                agent: Default::default(),
                agent_distro: String::new(),
                vendor_device: false,
                console_url: "https://192.0.2.102/console?uuid=a003-0003-0003-0003".into(),
                console_protocol: "rfb".into(),
                ha_restart_priority: String::new(),
                ha_order: 0,
                ha_start_delay: 0,
            },
            VmRecord {
                opaque_ref: "OpaqueRef:vm_4".into(),
                uuid: "a004-0004-0004-0004".into(),
                name_label: "staging-k8s-worker-01".into(),
                name_description: "Kubernetes Staging Node".into(),
                tags: Vec::new(),
                power_state: VmPowerState::Suspended,
                vcpus: 4,
                memory_actual_bytes: 17179869184,
                memory_dynamic_min: 8589934592,
                memory_dynamic_max: 17179869184,
                memory_static_max: 17179869184,
                os_name: "Alpine Linux 3.20 (x86_64)".into(),
                ip_address: "192.168.1.215".into(),
                host_ref: "OpaqueRef:host_2".into(),
                disk_size_bytes: 85899345920,
                cpu_usage_pct: 0.0,
                uptime_seconds: 0,
                is_template: false,
                is_default_template: false,
                ip_addresses: Vec::new(),
                agent: Default::default(),
                agent_distro: String::new(),
                vendor_device: false,
                console_url: "https://192.168.1.102/console?uuid=a004-0004-0004-0004".into(),
                console_protocol: "rfb".into(),
                ha_restart_priority: String::new(),
                ha_order: 0,
                ha_start_delay: 0,
            },
            VmRecord {
                opaque_ref: "OpaqueRef:vm_5".into(),
                uuid: "a005-0005-0005-0005".into(),
                name_label: "backup-veeam-proxy".into(),
                name_description: "Offline Backup Proxy (Scheduled Job)".into(),
                tags: Vec::new(),
                power_state: VmPowerState::Halted,
                vcpus: 4,
                memory_actual_bytes: 8589934592,
                memory_dynamic_min: 4294967296,
                memory_dynamic_max: 8589934592,
                memory_static_max: 8589934592,
                os_name: "AlmaLinux 9.4 (Seafoam Ocelot)".into(),
                ip_address: "---".into(),
                host_ref: "OpaqueRef:host_2".into(),
                disk_size_bytes: 107374182400,
                cpu_usage_pct: 0.0,
                uptime_seconds: 0,
                is_template: false,
                is_default_template: false,
                ip_addresses: Vec::new(),
                agent: Default::default(),
                agent_distro: String::new(),
                vendor_device: false,
                console_url: "https://192.168.1.102/console?uuid=a005-0005-0005-0005".into(),
                console_protocol: "rfb".into(),
                ha_restart_priority: String::new(),
                ha_order: 0,
                ha_start_delay: 0,
            },
        ];

        let srs = vec![
            SrRecord {
                opaque_ref: "OpaqueRef:sr_1".into(),
                uuid: "b001-0001-0001-0001".into(),
                name_label: "Local storage (xcp-host-01)".into(),
                name_description: "Local NVMe storage on host 1".into(),
                tags: Vec::new(),
                sr_type: "ext4".into(),
                physical_size_bytes: 2000398934016, // ~2 TB
                physical_utilisation_bytes: 852391280640, // ~852 GB
                shared: false,
                location: "/dev/nvme0n1p1".into(),
            },
            SrRecord {
                opaque_ref: "OpaqueRef:sr_2".into(),
                uuid: "b002-0002-0002-0002".into(),
                name_label: "SAN-iSCSI-Flash-Pool".into(),
                name_description: "Shared 10GbE TrueNAS iSCSI Target".into(),
                tags: Vec::new(),
                sr_type: "lvmoiscsi".into(),
                physical_size_bytes: 17592186044416, // 16 TB
                physical_utilisation_bytes: 7856429383680, // ~7.8 TB
                shared: true,
                location: "192.168.10.50:3260 (iqn.2005-10.org.freenas.ctl:xcp-pool)".into(),
            },
            SrRecord {
                opaque_ref: "OpaqueRef:sr_3".into(),
                uuid: "b003-0003-0003-0003".into(),
                name_label: "NFS ISO Library".into(),
                name_description: "Installation media and OS ISO images".into(),
                tags: Vec::new(),
                sr_type: "nfs_iso".into(),
                physical_size_bytes: 1099511627776, // 1 TB
                physical_utilisation_bytes: 429496729600, // 400 GB
                shared: true,
                location: "192.168.1.15:/mnt/storage/iso".into(),
            },
            SrRecord {
                opaque_ref: "OpaqueRef:sr_4".into(),
                uuid: "b004-0004-0004-0004".into(),
                name_label: "Backup-NFS-Archive".into(),
                name_description: "Synology NAS Backup Share (Ready to Attach)".into(),
                tags: Vec::new(),
                sr_type: "nfs".into(),
                physical_size_bytes: 8796093022208, // 8 TB
                physical_utilisation_bytes: 3298534883328, // 3.3 TB
                shared: true,
                location: "192.168.1.20:/volume1/xcp-backups".into(),
            },
        ];

        let networks = vec![
            NetworkRecord {
                opaque_ref: "OpaqueRef:net_1".into(),
                uuid: "c001-0001-0001-0001".into(),
                name_label: "Pool-wide network (eth0)".into(),
                name_description: "Primary Production LAN - Trunked".into(),
                tags: Vec::new(),
                bridge: "xenbr0".into(),
                mtu: 1500,
            },
            NetworkRecord {
                opaque_ref: "OpaqueRef:net_2".into(),
                uuid: "c002-0002-0002-0002".into(),
                name_label: "Storage Dedicated Network (eth1)".into(),
                name_description: "10GbE iSCSI Multipath Network".into(),
                tags: Vec::new(),
                bridge: "xenbr1".into(),
                mtu: 9000,
            },
            NetworkRecord {
                opaque_ref: "OpaqueRef:net_3".into(),
                uuid: "c003-0003-0003-0003".into(),
                name_label: "DMZ VLAN 100".into(),
                name_description: "Isolated Perimeter Network".into(),
                tags: Vec::new(),
                bridge: "xapi100".into(),
                mtu: 1500,
            },
        ];

        let tasks = vec![
            TaskRecord {
                opaque_ref: "OpaqueRef:task_1".into(),
                name_label: "SR.scan".into(),
                name_description: "Scanning SAN-iSCSI-Flash-Pool for changed VHDs".into(),
                status: TaskStatus::Success,
                progress: 1.0,
                created: "2026-03-30 14:15:02".into(),
                eta_seconds: 0,
            },
            TaskRecord {
                opaque_ref: "OpaqueRef:task_2".into(),
                name_label: "VM.snapshot".into(),
                name_description: "Creating live quiesced snapshot of prod-db-postgres-primary".into(),
                status: TaskStatus::Pending,
                progress: 0.72,
                created: "2026-03-30 14:22:15".into(),
                eta_seconds: 14,
            },
        ];

        let events = vec![
            SystemEvent {
                timestamp: "2026-03-30 14:22:15".into(),
                level: "INFO",
                source: "VM.snapshot".into(),
                description: "VSS quiesced snapshot request acknowledged by guest agent".into(),
            },
            SystemEvent {
                timestamp: "2026-03-30 14:15:02".into(),
                level: "INFO",
                source: "SR.scan".into(),
                description: "SR scan completed: 42 VHD records validated on SAN-iSCSI-Flash-Pool".into(),
            },
            SystemEvent {
                timestamp: "2026-03-30 13:40:19".into(),
                level: "SUCCESS",
                source: "session.login".into(),
                description: "Session authenticated with pool master 192.168.1.101 as root".into(),
            },
        ];

        let pifs = vec![
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host01_0".into(),
                uuid: "pif-k0-uuid".into(),
                device: "eth0".into(),
                mac: "00:1e:67:d8:a4:10".into(),
                ip: "192.0.2.101".into(),
                netmask: "255.255.255.0".into(),
                gateway: "192.0.2.1".into(),
                dns: "192.0.2.1".into(),
                carrier: true,
                speed_mbps: 10000,
                duplex: true,
                mtu: 1500,
                vlan: -1,
                management: true,
                host_ref: "OpaqueRef:host_1".into(),
                network_ref: "OpaqueRef:net_1".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host01_1".into(),
                uuid: "pif-k1-uuid".into(),
                device: "eth1".into(),
                mac: "00:1e:67:d8:a4:11".into(),
                ip: "10.10.20.101".into(),
                netmask: "255.255.255.0".into(),
                gateway: "".into(),
                dns: "".into(),
                carrier: true,
                speed_mbps: 10000,
                duplex: true,
                mtu: 9000,
                vlan: -1,
                management: false,
                host_ref: "OpaqueRef:host_1".into(),
                network_ref: "OpaqueRef:net_2".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host01_2".into(),
                uuid: "pif-k2-uuid".into(),
                device: "eth2".into(),
                mac: "00:1e:67:d8:a4:12".into(),
                ip: "".into(),
                netmask: "".into(),
                gateway: "".into(),
                dns: "".into(),
                carrier: false,
                speed_mbps: 1000,
                duplex: false,
                mtu: 1500,
                vlan: -1,
                management: false,
                host_ref: "OpaqueRef:host_1".into(),
                network_ref: "OpaqueRef:net_1".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host01_3".into(),
                uuid: "pif-k3-uuid".into(),
                device: "eth3".into(),
                mac: "00:1e:67:d8:a4:13".into(),
                ip: "".into(),
                netmask: "".into(),
                gateway: "".into(),
                dns: "".into(),
                carrier: false,
                speed_mbps: 1000,
                duplex: false,
                mtu: 1500,
                vlan: -1,
                management: false,
                host_ref: "OpaqueRef:host_1".into(),
                network_ref: "OpaqueRef:net_1".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host02_0".into(),
                uuid: "pif-u0-uuid".into(),
                device: "eth0".into(),
                mac: "00:1e:67:d8:b5:20".into(),
                ip: "192.0.2.102".into(),
                netmask: "255.255.255.0".into(),
                gateway: "192.0.2.1".into(),
                dns: "192.0.2.1".into(),
                carrier: true,
                speed_mbps: 10000,
                duplex: true,
                mtu: 1500,
                vlan: -1,
                management: true,
                host_ref: "OpaqueRef:host_2".into(),
                network_ref: "OpaqueRef:net_1".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host02_1".into(),
                uuid: "pif-u1-uuid".into(),
                device: "eth1".into(),
                mac: "00:1e:67:d8:b5:21".into(),
                ip: "10.10.20.102".into(),
                netmask: "255.255.255.0".into(),
                gateway: "".into(),
                dns: "".into(),
                carrier: true,
                speed_mbps: 10000,
                duplex: true,
                mtu: 9000,
                vlan: -1,
                management: false,
                host_ref: "OpaqueRef:host_2".into(),
                network_ref: "OpaqueRef:net_2".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host03_0".into(),
                uuid: "pif-s0-uuid".into(),
                device: "eth0".into(),
                mac: "00:1e:67:d8:c6:30".into(),
                ip: "192.0.2.103".into(),
                netmask: "255.255.255.0".into(),
                gateway: "192.0.2.1".into(),
                dns: "192.0.2.1".into(),
                carrier: true,
                speed_mbps: 10000,
                duplex: true,
                mtu: 1500,
                vlan: -1,
                management: true,
                host_ref: "OpaqueRef:host_3".into(),
                network_ref: "OpaqueRef:net_1".into(),
            },
            PifRecord {
                opaque_ref: "OpaqueRef:pif_host03_1".into(),
                uuid: "pif-s1-uuid".into(),
                device: "eth1".into(),
                mac: "00:1e:67:d8:c6:31".into(),
                ip: "10.10.20.103".into(),
                netmask: "255.255.255.0".into(),
                gateway: "".into(),
                dns: "".into(),
                carrier: true,
                speed_mbps: 10000,
                duplex: true,
                mtu: 9000,
                vlan: -1,
                management: false,
                host_ref: "OpaqueRef:host_3".into(),
                network_ref: "OpaqueRef:net_2".into(),
            },
        ];

        let vifs = vec![
            VifRecord {
                opaque_ref: "OpaqueRef:vif_vm1_0".into(),
                uuid: "vif-vm1-0-uuid".into(),
                device: "0".into(),
                mac: "7a:42:1a:8b:20:01".into(),
                mtu: 1500,
                currently_attached: true,
                ip_address: "192.0.2.155".into(),
                qos_rate: "Unlimited".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                network_ref: "OpaqueRef:net_1".into(),
                vlan: 0,
            },
            VifRecord {
                opaque_ref: "OpaqueRef:vif_vm1_1".into(),
                uuid: "vif-vm1-1-uuid".into(),
                device: "1".into(),
                mac: "7a:42:1a:8b:20:02".into(),
                mtu: 9000,
                currently_attached: true,
                ip_address: "10.10.20.155".into(),
                qos_rate: "Unlimited".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                network_ref: "OpaqueRef:net_2".into(),
                vlan: 0,
            },
            VifRecord {
                opaque_ref: "OpaqueRef:vif_vm2_0".into(),
                uuid: "vif-vm2-0-uuid".into(),
                device: "0".into(),
                mac: "7a:42:1a:8b:20:03".into(),
                mtu: 1500,
                currently_attached: true,
                ip_address: "192.0.2.156".into(),
                qos_rate: "Unlimited".into(),
                vm_ref: "OpaqueRef:vm_2".into(),
                network_ref: "OpaqueRef:net_1".into(),
                vlan: 0,
            },
            VifRecord {
                opaque_ref: "OpaqueRef:vif_vm3_0".into(),
                uuid: "vif-vm3-0-uuid".into(),
                device: "0".into(),
                mac: "7a:42:1a:8b:20:04".into(),
                mtu: 1500,
                currently_attached: true,
                ip_address: "192.0.2.150".into(),
                qos_rate: "Unlimited".into(),
                vm_ref: "OpaqueRef:vm_3".into(),
                network_ref: "OpaqueRef:net_1".into(),
                vlan: 0,
            },
            VifRecord {
                opaque_ref: "OpaqueRef:vif_vm4_0".into(),
                uuid: "vif-vm4-0-uuid".into(),
                device: "0".into(),
                mac: "7a:42:1a:8b:20:05".into(),
                mtu: 1500,
                currently_attached: true,
                ip_address: "192.0.2.151".into(),
                qos_rate: "Unlimited".into(),
                vm_ref: "OpaqueRef:vm_4".into(),
                network_ref: "OpaqueRef:net_1".into(),
                vlan: 0,
            },
        ];

        let mut device_cfg_iscsi = std::collections::HashMap::new();
        device_cfg_iscsi.insert("target".into(), "192.168.10.50".into());
        device_cfg_iscsi.insert("targetIQN".into(), "iqn.2005-10.org.freenas.ctl:xcp-pool".into());
        device_cfg_iscsi.insert("port".into(), "3260".into());

        let mut device_cfg_nfs = std::collections::HashMap::new();
        device_cfg_nfs.insert("server".into(), "192.168.1.15".into());
        device_cfg_nfs.insert("serverpath".into(), "/mnt/storage/iso".into());

        let mut device_cfg_backup = std::collections::HashMap::new();
        device_cfg_backup.insert("server".into(), "192.168.1.20".into());
        device_cfg_backup.insert("serverpath".into(), "/volume1/xcp-backups".into());

        let mut device_cfg_local = std::collections::HashMap::new();
        device_cfg_local.insert("device".into(), "/dev/nvme0n1p1".into());

        let pbds = vec![
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_k_sr1".into(),
                uuid: "pbd-k-sr1-uuid".into(),
                host_ref: "OpaqueRef:host_1".into(),
                sr_ref: "OpaqueRef:sr_1".into(),
                device_config: device_cfg_local,
                currently_attached: true,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_k_sr2".into(),
                uuid: "pbd-k-sr2-uuid".into(),
                host_ref: "OpaqueRef:host_1".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                device_config: device_cfg_iscsi.clone(),
                currently_attached: true,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_u_sr2".into(),
                uuid: "pbd-u-sr2-uuid".into(),
                host_ref: "OpaqueRef:host_2".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                device_config: device_cfg_iscsi.clone(),
                currently_attached: true,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_s_sr2".into(),
                uuid: "pbd-s-sr2-uuid".into(),
                host_ref: "OpaqueRef:host_3".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                device_config: device_cfg_iscsi.clone(),
                currently_attached: true,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_k_sr3".into(),
                uuid: "pbd-k-sr3-uuid".into(),
                host_ref: "OpaqueRef:host_1".into(),
                sr_ref: "OpaqueRef:sr_3".into(),
                device_config: device_cfg_nfs.clone(),
                currently_attached: true,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_u_sr3".into(),
                uuid: "pbd-u-sr3-uuid".into(),
                host_ref: "OpaqueRef:host_2".into(),
                sr_ref: "OpaqueRef:sr_3".into(),
                device_config: device_cfg_nfs.clone(),
                currently_attached: true,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_s_sr3".into(),
                uuid: "pbd-s-sr3-uuid".into(),
                host_ref: "OpaqueRef:host_3".into(),
                sr_ref: "OpaqueRef:sr_3".into(),
                device_config: device_cfg_nfs.clone(),
                currently_attached: true,
            },
            // Detached/Unplugged PBDs for sr_4 (Attachable / Connectable Storage Repository)
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_k_sr4".into(),
                uuid: "pbd-k-sr4-uuid".into(),
                host_ref: "OpaqueRef:host_1".into(),
                sr_ref: "OpaqueRef:sr_4".into(),
                device_config: device_cfg_backup.clone(),
                currently_attached: false,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_u_sr4".into(),
                uuid: "pbd-u-sr4-uuid".into(),
                host_ref: "OpaqueRef:host_2".into(),
                sr_ref: "OpaqueRef:sr_4".into(),
                device_config: device_cfg_backup.clone(),
                currently_attached: false,
            },
            PbdRecord {
                opaque_ref: "OpaqueRef:pbd_s_sr4".into(),
                uuid: "pbd-s-sr4-uuid".into(),
                host_ref: "OpaqueRef:host_3".into(),
                sr_ref: "OpaqueRef:sr_4".into(),
                device_config: device_cfg_backup,
                currently_attached: false,
            },
        ];

        let vdis = vec![
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_vm1_root".into(),
                uuid: "vdi-vm1-root-uuid".into(),
                name_label: "docker-node-01 Root Disk".into(),
                name_description: "System OS disk Debian 12".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                virtual_size_bytes: 64424509440, // 60 GB
                physical_utilisation_bytes: 38654705664, // 36 GB
                vdi_type: "user".into(),
                read_only: false,
                sharable: false,
                is_a_snapshot: false,
                location: "vhd/vdi-vm1-root.vhd".into(),
            },
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_vm1_data".into(),
                uuid: "vdi-vm1-data-uuid".into(),
                name_label: "docker-node-01 Data Volume".into(),
                name_description: "Docker persistent volume storage".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                virtual_size_bytes: 128849018880, // 120 GB
                physical_utilisation_bytes: 75161927680, // 70 GB
                vdi_type: "user".into(),
                read_only: false,
                sharable: false,
                is_a_snapshot: false,
                location: "vhd/vdi-vm1-data.vhd".into(),
            },
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_vm2_root".into(),
                uuid: "vdi-vm2-root-uuid".into(),
                name_label: "k8s-node-Worker-01 Root".into(),
                name_description: "Kubernetes node OS disk".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                virtual_size_bytes: 85899345920, // 80 GB
                physical_utilisation_bytes: 42949672960, // 40 GB
                vdi_type: "user".into(),
                read_only: false,
                sharable: false,
                is_a_snapshot: false,
                location: "vhd/vdi-vm2-root.vhd".into(),
            },
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_vm3_root".into(),
                uuid: "vdi-vm3-root-uuid".into(),
                name_label: "Pfsense-Gateway-FW Root".into(),
                name_description: "Firewall OS disk".into(),
                sr_ref: "OpaqueRef:sr_1".into(),
                virtual_size_bytes: 32212254720, // 30 GB
                physical_utilisation_bytes: 8589934592, // 8 GB
                vdi_type: "user".into(),
                read_only: false,
                sharable: false,
                is_a_snapshot: false,
                location: "vhd/vdi-vm3-root.vhd".into(),
            },
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_vm4_root".into(),
                uuid: "vdi-vm4-root-uuid".into(),
                name_label: "Win-Test-Lab-2022 Disk".into(),
                name_description: "Windows Server system volume".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                virtual_size_bytes: 107374182400, // 100 GB
                physical_utilisation_bytes: 48318382080, // 45 GB
                vdi_type: "user".into(),
                read_only: false,
                sharable: false,
                is_a_snapshot: false,
                location: "vhd/vdi-vm4-root.vhd".into(),
            },
            // ISO Library VDIs
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_iso_tools".into(),
                uuid: "vdi-iso-tools-uuid".into(),
                name_label: "guest-tools-iso-7.30".into(),
                name_description: "XCP-ng Windows & Linux Guest Tools 7.30".into(),
                sr_ref: "OpaqueRef:sr_3".into(),
                virtual_size_bytes: 104857600, // 100 MB
                physical_utilisation_bytes: 104857600,
                vdi_type: "system".into(),
                read_only: true,
                sharable: true,
                is_a_snapshot: false,
                location: "guest-tools.iso".into(),
            },
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_iso_debian".into(),
                uuid: "vdi-iso-debian-uuid".into(),
                name_label: "debian-12.5.0-amd64-netinst.iso".into(),
                name_description: "Debian GNU/Linux 12.5 NetInstall".into(),
                sr_ref: "OpaqueRef:sr_3".into(),
                virtual_size_bytes: 650117120, // ~620 MB
                physical_utilisation_bytes: 650117120,
                vdi_type: "system".into(),
                read_only: true,
                sharable: true,
                is_a_snapshot: false,
                location: "debian-12.5.0-amd64-netinst.iso".into(),
            },
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_iso_win2022".into(),
                uuid: "vdi-iso-win2022-uuid".into(),
                name_label: "Windows_Server_2022_x64.iso".into(),
                name_description: "Windows Server 2022 Evaluation Edition".into(),
                sr_ref: "OpaqueRef:sr_3".into(),
                virtual_size_bytes: 5153960755, // 4.8 GB
                physical_utilisation_bytes: 5153960755,
                vdi_type: "system".into(),
                read_only: true,
                sharable: true,
                is_a_snapshot: false,
                location: "Windows_Server_2022.iso".into(),
            },
            // Spare unattached VDI ready to be attached to any VM
            VdiRecord {
                opaque_ref: "OpaqueRef:vdi_spare_50g".into(),
                uuid: "vdi-spare-50g-uuid".into(),
                name_label: "Spare-Shared-Database-Vol".into(),
                name_description: "Pre-provisioned database volume ready to attach".into(),
                sr_ref: "OpaqueRef:sr_2".into(),
                virtual_size_bytes: 53687091200, // 50 GB
                physical_utilisation_bytes: 10737418240, // 10 GB
                vdi_type: "user".into(),
                read_only: false,
                sharable: true,
                is_a_snapshot: false,
                location: "vhd/spare-db-vol.vhd".into(),
            },
        ];

        let vbds = vec![
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm1_0".into(),
                uuid: "vbd-vm1-0-uuid".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                vdi_ref: "OpaqueRef:vdi_vm1_root".into(),
                userdevice: "0".into(),
                device: "xvda".into(),
                bootable: true,
                mode: "RW".into(),
                vbd_type: "Disk".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm1_1".into(),
                uuid: "vbd-vm1-1-uuid".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                vdi_ref: "OpaqueRef:vdi_vm1_data".into(),
                userdevice: "1".into(),
                device: "xvdb".into(),
                bootable: false,
                mode: "RW".into(),
                vbd_type: "Disk".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm1_cd".into(),
                uuid: "vbd-vm1-cd-uuid".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                vdi_ref: "OpaqueRef:vdi_iso_tools".into(),
                userdevice: "3".into(),
                device: "xvdd".into(),
                bootable: false,
                mode: "RO".into(),
                vbd_type: "CD".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm2_0".into(),
                uuid: "vbd-vm2-0-uuid".into(),
                vm_ref: "OpaqueRef:vm_2".into(),
                vdi_ref: "OpaqueRef:vdi_vm2_root".into(),
                userdevice: "0".into(),
                device: "xvda".into(),
                bootable: true,
                mode: "RW".into(),
                vbd_type: "Disk".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm2_cd".into(),
                uuid: "vbd-vm2-cd-uuid".into(),
                vm_ref: "OpaqueRef:vm_2".into(),
                vdi_ref: "".into(),
                userdevice: "3".into(),
                device: "xvdd".into(),
                bootable: false,
                mode: "RO".into(),
                vbd_type: "CD".into(),
                currently_attached: true,
                empty: true,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm3_0".into(),
                uuid: "vbd-vm3-0-uuid".into(),
                vm_ref: "OpaqueRef:vm_3".into(),
                vdi_ref: "OpaqueRef:vdi_vm3_root".into(),
                userdevice: "0".into(),
                device: "xvda".into(),
                bootable: true,
                mode: "RW".into(),
                vbd_type: "Disk".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm4_0".into(),
                uuid: "vbd-vm4-0-uuid".into(),
                vm_ref: "OpaqueRef:vm_4".into(),
                vdi_ref: "OpaqueRef:vdi_vm4_root".into(),
                userdevice: "0".into(),
                device: "xvda".into(),
                bootable: true,
                mode: "RW".into(),
                vbd_type: "Disk".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
            VbdRecord {
                opaque_ref: "OpaqueRef:vbd_vm4_cd".into(),
                uuid: "vbd-vm4-cd-uuid".into(),
                vm_ref: "OpaqueRef:vm_4".into(),
                vdi_ref: "OpaqueRef:vdi_iso_win2022".into(),
                userdevice: "3".into(),
                device: "xvdd".into(),
                bootable: false,
                mode: "RO".into(),
                vbd_type: "CD".into(),
                currently_attached: true,
                empty: false,
                qos_rate: "Unlimited".into(),
            },
        ];

        let snapshots = vec![
            SnapshotRecord {
                opaque_ref: "OpaqueRef:snap_vm1_1".into(),
                uuid: "snap-vm1-1-uuid".into(),
                name_label: "Base OS Clean Install".into(),
                name_description: "Initial clean installation of Ubuntu 22.04 LTS".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                snapshot_time: "2026-11-10 09:30:00".into(),
                snapshot_type: SnapshotType::DiskOnly,
                size_bytes: 21474836480, // 20 GB
                is_current: false,
                parent_snapshot_ref: None,
            },
            SnapshotRecord {
                opaque_ref: "OpaqueRef:snap_vm1_2".into(),
                uuid: "snap-vm1-2-uuid".into(),
                name_label: "Pre-Docker Setup".into(),
                name_description: "System packages updated before installing container runtime".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                snapshot_time: "2026-11-12 14:15:22".into(),
                snapshot_type: SnapshotType::DiskOnly,
                size_bytes: 23622320128, // 22 GB
                is_current: false,
                parent_snapshot_ref: Some("OpaqueRef:snap_vm1_1".into()),
            },
            SnapshotRecord {
                opaque_ref: "OpaqueRef:snap_vm1_3".into(),
                uuid: "snap-vm1-3-uuid".into(),
                name_label: "Production Checkpoint".into(),
                name_description: "Live state with active services and memory checkpoint".into(),
                vm_ref: "OpaqueRef:vm_1".into(),
                snapshot_time: "2026-11-15 18:40:05".into(),
                snapshot_type: SnapshotType::DiskAndMemory,
                size_bytes: 25769803776, // 24 GB
                is_current: true,
                parent_snapshot_ref: Some("OpaqueRef:snap_vm1_2".into()),
            },
            SnapshotRecord {
                opaque_ref: "OpaqueRef:snap_vm4_1".into(),
                uuid: "snap-vm4-1-uuid".into(),
                name_label: "Sysprep Initial Baseline".into(),
                name_description: "Windows Server 2022 fresh out-of-box experience".into(),
                vm_ref: "OpaqueRef:vm_4".into(),
                snapshot_time: "2026-11-08 11:20:00".into(),
                snapshot_type: SnapshotType::DiskOnly,
                size_bytes: 42949672960, // 40 GB
                is_current: false,
                parent_snapshot_ref: None,
            },
            SnapshotRecord {
                opaque_ref: "OpaqueRef:snap_vm4_2".into(),
                uuid: "snap-vm4-2-uuid".into(),
                name_label: "Domain Controller Configured".into(),
                name_description: "Active Directory Domain Services and DNS role checkpoint".into(),
                vm_ref: "OpaqueRef:vm_4".into(),
                snapshot_time: "2026-11-14 16:10:00".into(),
                snapshot_type: SnapshotType::DiskAndMemory,
                size_bytes: 48318382080, // 45 GB
                is_current: true,
                parent_snapshot_ref: Some("OpaqueRef:snap_vm4_1".into()),
            },
        ];

        Self {
            pool,
            hosts,
            vms,
            srs,
            networks,
            pifs,
            vifs,
            vbds,
            vdis,
            pbds,
            tasks,
            events,
            snapshots,
            connected: true,
            connection_address: "192.168.1.101:443 (HTTPS)".into(),
            session_id: "OpaqueRef:mock_session".into(),
            is_slave_redirected: false,
            redirect_master_ip: None,
            api_url: String::new(),
            is_demo: true,
            pve: Default::default(),
            link_lost: None,
            login_refused: None,
            power_ops: Default::default(),
        }
    }

    /// No pool at all: a new installation before the first connection.
    pub fn no_pool() -> Self {
        let mut s = Self::empty("");
        s.connection_address = "Not connected".into();
        s
    }

    /// True for the placeholder of `no_pool()` (nothing to show in the tree).
    pub fn is_placeholder(&self) -> bool {
        !self.is_demo && !self.connected && self.pool.opaque_ref.is_empty() && self.connection_address == "Not connected"
    }

    /// No session, and none being opened: nothing of this pool can be used. A pool that stopped
    /// answering is not offline: its worker keeps trying (`link_lost`).
    pub fn is_offline(&self) -> bool {
        !self.connected && !self.connection_address.starts_with("Connecting to ")
    }

    /// Forget the pool after a disconnection; the event log stays.
    pub fn clear_pool(&mut self) {
        let events = std::mem::take(&mut self.events);
        *self = Self::no_pool();
        self.events = events;
    }

    /// A blank pool view, used while a real connection is being established.
    pub fn empty(address: &str) -> Self {
        Self {
            pool: PoolRecord {
                opaque_ref: String::new(),
                uuid: String::new(),
                name_label: address.to_string(),
                name_description: String::new(),
                tags: Vec::new(),
                master_host_ref: String::new(),
                default_sr_ref: String::new(),
                ha_enabled: false,
                ha_host_failures_to_tolerate: 0,
                ha_plan_exists_for: 0,
                ha_overcommitted: false,
                ha_statefiles: Vec::new(),
                backend: String::new(),
            },
            hosts: Vec::new(),
            vms: Vec::new(),
            srs: Vec::new(),
            networks: Vec::new(),
            pifs: Vec::new(),
            vifs: Vec::new(),
            vbds: Vec::new(),
            vdis: Vec::new(),
            pbds: Vec::new(),
            tasks: Vec::new(),
            events: Vec::new(),
            snapshots: Vec::new(),
            connected: false,
            connection_address: format!("Connecting to {}...", address),
            session_id: String::new(),
            is_slave_redirected: false,
            redirect_master_ip: None,
            api_url: String::new(),
            is_demo: false,
            pve: Default::default(),
            link_lost: None,
            login_refused: None,
            power_ops: Default::default(),
        }
    }

    /// Apply an event coming from this pool's XenAPI worker.
    /// The pool is a Proxmox VE cluster (only part of the XCP-ng features apply).
    pub fn is_proxmox(&self) -> bool {
        self.pool.backend == "proxmox"
    }

    /// Key that names a VM across every connected pool / cluster (Remote link,
    /// remembered Remote Desktop login). XCP-ng UUIDs are unique already;
    /// Proxmox ids are only "pve-qemu-<vmid>", so they get the cluster in front.
    pub fn vm_key(&self, vm: &VmRecord) -> String {
        vm_link_key(&self.pool.uuid, &vm.uuid)
    }

    pub fn apply_event(&mut self, event: &crate::xenapi::XenEvent, now: &str) {
        use crate::xenapi::XenEvent;
        match event {
            XenEvent::Connected { session_id, address, is_slave_redirected, api_url } => {
                if self.is_demo {
                    // Never mix demo objects with a real pool
                    let events = std::mem::take(&mut self.events);
                    *self = ClusterState::empty(address);
                    self.events = events;
                }
                self.power_ops.clear();
                self.connected = true;
                self.connection_address = address.clone();
                self.session_id = session_id.clone();
                self.is_slave_redirected = *is_slave_redirected;
                self.api_url = api_url.clone();
                self.link_lost = None;
                self.login_refused = None;
                self.push_event(now, "SUCCESS", "session.login", format!("Authenticated session on {}", address));
            }
            XenEvent::ConnectionLost(reason) => {
                self.connected = false;
                self.link_lost = Some(reason.clone());
                self.push_event(now, "ERROR", "connection", format!("{} is not reachable: {} — shown as disconnected, retrying", self.connection_address, reason));
            }
            XenEvent::LoginRefused(why) => {
                self.connected = false;
                self.link_lost = None;
                self.login_refused = Some(why.clone());
                self.push_event(now, "ERROR", "connection", format!("{}: {} — disconnected, connect again to retry", self.connection_address, why));
            }
            XenEvent::ConnectionRestored => {
                self.connected = true;
                self.link_lost = None;
                self.login_refused = None;
                self.push_event(now, "SUCCESS", "connection", format!("{} answers again: connection restored", self.connection_address));
            }
            XenEvent::Disconnected => self.clear_pool(),
            XenEvent::ConnectionFailed(err) => {
                if !self.connected {
                    self.connection_address = "Connection failed".into();
                }
                self.push_event(now, "ERROR", "connection", err.clone())
            }
            // The last refresh of a pool just disconnected: too late
            XenEvent::RecordsUpdated { .. } if self.is_placeholder() => {}
            XenEvent::RecordsUpdated { pool, hosts, vms, srs, networks, pifs, vifs, vbds, vdis, pbds, tasks, snapshots } => {
                if let Some(p) = pool {
                    self.pool = p.clone();
                }
                // A real pool can legitimately have zero VMs / SRs, but always has hosts:
                // an empty host list means the fetch failed, so keep the previous view.
                if hosts.is_empty() {
                    return;
                }
                self.hosts = hosts.clone();
                self.vms = vms.clone();
                self.srs = srs.clone();
                self.networks = networks.clone();
                self.pifs = pifs.clone();
                self.vifs = vifs.clone();
                self.vbds = vbds.clone();
                self.vdis = vdis.clone();
                self.pbds = pbds.clone();
                self.tasks = tasks.clone();
                self.snapshots = snapshots.clone();
                self.settle_power();
            }
            XenEvent::PowerProgress { vm_ref, action, stage } => self.power_progress(vm_ref, action, stage),
            XenEvent::TaskCompleted { task_name, success, message } => {
                self.push_event(now, if *success { "INFO" } else { "ERROR" }, task_name, message.clone())
            }
            XenEvent::Error(err) => self.push_event(now, "ERROR", "xenapi", err.clone()),
            XenEvent::RrdData { .. } => {} // consumed by the Performance tab
            XenEvent::PveExtra(extra) => self.pve = (**extra).clone(),
            XenEvent::PveFiles { .. } => {} // consumed by the file browser
            XenEvent::PveData { .. } => {} // consumed by the Proxmox administration windows
            XenEvent::XapiData { .. } => {} // consumed by the XCP-ng administration window
            XenEvent::HaMaxFailures(..) => {}
        }
    }

    pub fn push_event(&mut self, now: &str, level: &'static str, source: &str, description: String) {
        self.events.insert(0, SystemEvent {
            timestamp: now.to_string(),
            level: level,
            source: source.to_string(),
            description,
        });
        self.events.truncate(500);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn disconnecting_forgets_the_pool() {
        use crate::xenapi::XenEvent;
        let mut st = ClusterState::mock_cluster();
        st.is_demo = false;
        assert!(!st.is_offline());
        let (events, hosts) = (st.events.len(), st.hosts.clone());
        st.apply_event(&XenEvent::Disconnected, "now");
        assert!(st.is_offline() && st.is_placeholder());
        assert!(st.hosts.is_empty() && st.vms.is_empty());
        assert_eq!(st.events.len(), events, "the log stays");
        // a refresh already on its way does not bring it back
        let late = XenEvent::RecordsUpdated { pool: None, hosts, vms: vec![], srs: vec![], networks: vec![], pifs: vec![], vifs: vec![], vbds: vec![], vdis: vec![], pbds: vec![], tasks: vec![], snapshots: vec![] };
        st.apply_event(&late, "now");
        assert!(st.hosts.is_empty());
        assert!(!ClusterState::empty("192.0.2.1").is_offline(), "connecting");
    }

    #[test]
    fn power_command_is_tracked_until_the_state_changes() {
        use super::{ClusterState, PowerStage, VmPowerState};
        let mut s = ClusterState::mock_cluster();
        let i = s.vms.iter().position(|v| v.power_state == VmPowerState::Halted).unwrap();
        let r = s.vms[i].opaque_ref.clone();
        assert!(s.begin_power(&r, "start"));
        assert!(!s.begin_power(&r, "start"), "no double start");
        s.power_progress(&r, "start", &PowerStage::Accepted);
        s.settle_power();
        assert_eq!(s.power_pending(&r).unwrap().stage, PowerStage::Accepted);
        s.power_progress(&r, "start", &PowerStage::Done);
        s.settle_power();
        assert!(s.power_pending(&r).is_some(), "still off in the records");
        s.vms[i].power_state = VmPowerState::Running;
        s.settle_power();
        assert!(s.power_ops.is_empty());

        // A forced shutdown replaces the clean one, whose late failure does not count
        assert!(s.begin_power(&r, "shutdown"));
        assert!(s.begin_power(&r, "force_shutdown"));
        s.power_progress(&r, "shutdown", &PowerStage::Failed("x".into()));
        assert!(s.power_pending(&r).is_some());
        s.power_progress(&r, "force_shutdown", &PowerStage::Failed("no".into()));
        assert!(s.power_pending(&r).is_none());
        assert!(s.power_ops[&r].describe().contains("failed: no"));

        // A reboot ends with the server's answer
        assert!(s.begin_power(&r, "reboot"));
        s.settle_power();
        assert!(s.power_pending(&r).is_some());
        s.power_progress(&r, "reboot", &PowerStage::Done);
        assert!(s.power_ops.is_empty());
    }

    #[test]
    fn task_eta_like_xo() {
        // 17 min elapsed at 85% -> 3 min left
        assert_eq!(super::task_eta(0, 1020, 0.85), Some(180));
        assert_eq!(super::task_eta(0, 1020, 0.0), None);
        assert_eq!(super::task_eta(100, 50, 0.5), None);
        assert_eq!(super::human_duration(180), "3 minutes");
        assert_eq!(super::human_duration(7300), "2 hours");
        assert_eq!(super::human_duration(1), "1 second");
        let t = super::TaskRecord {
            opaque_ref: String::new(),
            name_label: String::new(),
            name_description: String::new(),
            status: super::TaskStatus::Pending,
            progress: 0.5,
            created: "20261202T10:00:00Z".into(),
            eta_seconds: 0,
        };
        let start = t.created_unix().unwrap();
        assert_eq!(t.eta_from(start + 600), Some(600));
        let pve = super::TaskRecord { created: "1764000000".into(), ..t };
        assert_eq!(pve.created_unix(), Some(1764000000));
    }

    #[test]
    fn pif_link_labels() {
        assert_eq!(super::PifRecord::speed_text(2500), "2.5 Gbps");
        assert_eq!(super::PifRecord::speed_text(10000), "10 Gbps");
        assert_eq!(super::PifRecord::speed_text(100), "100 Mbps");
        assert_eq!(super::PifRecord::speed_text(0), "unknown");
    }

    use super::*;

    #[test]
    fn test_mock_cluster_networking_inventory() {
        let cluster = ClusterState::mock_cluster();
        // Check hosts have physical network adapters (PIFs)
        assert!(!cluster.pifs.is_empty());
        let host01_pifs: Vec<_> = cluster.pifs.iter().filter(|p| p.host_ref == "OpaqueRef:host_1").collect();
        assert_eq!(host01_pifs.len(), 4);
        assert_eq!(host01_pifs[0].device, "eth0");
        assert_eq!(host01_pifs[0].speed_mbps, 10000);
        assert!(host01_pifs[0].management);

        // Check VMs have virtual network interfaces (VIFs)
        assert!(!cluster.vifs.is_empty());
        let vm1_vifs: Vec<_> = cluster.vifs.iter().filter(|v| v.vm_ref == "OpaqueRef:vm_1").collect();
        assert_eq!(vm1_vifs.len(), 2);
        assert_eq!(vm1_vifs[0].device, "0");
        assert!(vm1_vifs[0].currently_attached);
        assert!(vm1_vifs[0].mac.starts_with("7a:"));
    }

    #[test]
    fn test_pif_and_vif_serialization() {
        let pif = PifRecord {
            opaque_ref: "OpaqueRef:pif_test".into(),
            uuid: "test-uuid".into(),
            device: "eth0".into(),
            mac: "00:1e:67:aa:bb:cc".into(),
            ip: "192.168.1.50".into(),
            netmask: "255.255.255.0".into(),
            gateway: "192.168.1.1".into(),
            dns: "192.168.1.1".into(),
            carrier: true,
            speed_mbps: 10000,
            duplex: true,
            mtu: 1500,
            vlan: -1,
            management: true,
            host_ref: "OpaqueRef:host_1".into(),
            network_ref: "OpaqueRef:net_1".into(),
        };
        let json = serde_json::to_string(&pif).unwrap();
        let decoded: PifRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.device, "eth0");
        assert_eq!(decoded.speed_mbps, 10000);

        let vif = VifRecord {
            opaque_ref: "OpaqueRef:vif_test".into(),
            uuid: "vif-uuid".into(),
            device: "0".into(),
            mac: "7a:42:1a:8b:20:99".into(),
            mtu: 1500,
            currently_attached: true,
            ip_address: "192.168.1.150".into(),
            qos_rate: "Unlimited".into(),
            vm_ref: "OpaqueRef:vm_1".into(),
            network_ref: "OpaqueRef:net_1".into(),
            vlan: 0,
        };
        let vif_json = serde_json::to_string(&vif).unwrap();
        let vif_decoded: VifRecord = serde_json::from_str(&vif_json).unwrap();
        assert_eq!(vif_decoded.mac, "7a:42:1a:8b:20:99");
        assert!(vif_decoded.currently_attached);
    }

    #[test]
    fn test_mock_cluster_storage_inventory() {
        let cluster = ClusterState::mock_cluster();
        // Check PBDs (Physical Block Devices linking Hosts to SRs)
        assert!(!cluster.pbds.is_empty());
        let host01_pbds: Vec<_> = cluster.pbds.iter().filter(|p| p.host_ref == "OpaqueRef:host_1").collect();
        assert!(!host01_pbds.is_empty());
        // Verify sr_4 is present as attachable/unplugged
        let detached_pbds: Vec<_> = cluster.pbds.iter().filter(|p| !p.currently_attached).collect();
        assert_eq!(detached_pbds.len(), 3); // 3 hosts have sr_4 ready to attach

        // Check VDIs (Virtual Disk Images)
        assert!(!cluster.vdis.is_empty());
        let iso_vdis: Vec<_> = cluster.vdis.iter().filter(|v| v.sr_ref == "OpaqueRef:sr_3").collect();
        assert_eq!(iso_vdis.len(), 3);

        // Check VBDs (Disks attached to VMs)
        assert!(!cluster.vbds.is_empty());
        let vm1_vbds: Vec<_> = cluster.vbds.iter().filter(|v| v.vm_ref == "OpaqueRef:vm_1").collect();
        assert_eq!(vm1_vbds.len(), 3); // 2 disks + 1 cdrom
        assert_eq!(vm1_vbds[0].device, "xvda");
        assert!(vm1_vbds[0].bootable);
        assert!(vm1_vbds[0].currently_attached);
    }

    #[test]
    fn test_vbd_and_vdi_operations() {
        let mut vbd = VbdRecord {
            opaque_ref: "OpaqueRef:vbd_test_1".into(),
            uuid: "test-uuid-vbd".into(),
            vm_ref: "OpaqueRef:vm_test".into(),
            vdi_ref: "".into(),
            userdevice: "3".into(),
            device: "xvdd".into(),
            bootable: false,
            mode: "RO".into(),
            vbd_type: "CD".into(),
            currently_attached: true,
            empty: true,
            qos_rate: "".into(),
        };

        // Insert ISO media
        vbd.vdi_ref = "OpaqueRef:vdi_iso_1".into();
        vbd.empty = false;
        assert_eq!(vbd.vdi_ref, "OpaqueRef:vdi_iso_1");
        assert!(!vbd.empty);

        // Eject ISO media
        vbd.vdi_ref = "".into();
        vbd.empty = true;
        assert!(vbd.empty);

        // Serialization check
        let json = serde_json::to_string(&vbd).expect("Serialization failed");
        let decoded: VbdRecord = serde_json::from_str(&json).expect("Deserialization failed");
        assert_eq!(decoded.userdevice, "3");
        assert_eq!(decoded.vbd_type, "CD");
    }

    #[test]
    fn test_pbd_plug_unplug_lifecycle() {
        let mut pbd = PbdRecord {
            opaque_ref: "OpaqueRef:pbd_test_1".into(),
            uuid: "pbd-test-uuid".into(),
            host_ref: "OpaqueRef:host_1".into(),
            sr_ref: "OpaqueRef:sr_test".into(),
            device_config: std::collections::HashMap::new(),
            currently_attached: false,
        };

        assert!(!pbd.currently_attached);
        // Plug
        pbd.currently_attached = true;
        assert!(pbd.currently_attached);
        // Unplug
        pbd.currently_attached = false;
        assert!(!pbd.currently_attached);

        let json = serde_json::to_string(&pbd).expect("Serialization failed");
        let decoded: PbdRecord = serde_json::from_str(&json).expect("Deserialization failed");
        assert_eq!(decoded.opaque_ref, "OpaqueRef:pbd_test_1");
    }

    #[test]
    fn test_snapshot_records_and_lifecycle() {
        let cluster = ClusterState::mock_cluster();
        assert!(!cluster.snapshots.is_empty());
        let vm1_snaps: Vec<_> = cluster.snapshots.iter().filter(|s| s.vm_ref == "OpaqueRef:vm_1").collect();
        assert_eq!(vm1_snaps.len(), 3);
        assert_eq!(vm1_snaps[0].snapshot_type, SnapshotType::DiskOnly);
        assert_eq!(vm1_snaps[2].snapshot_type, SnapshotType::DiskAndMemory);
        assert!(vm1_snaps[2].is_current);

        let snap = SnapshotRecord {
            opaque_ref: "OpaqueRef:test_snap".into(),
            uuid: "test-snap-uuid".into(),
            name_label: "Test Snap".into(),
            name_description: "Unit test snapshot".into(),
            vm_ref: "OpaqueRef:vm_1".into(),
            snapshot_time: "2026-11-17 12:00:00".into(),
            snapshot_type: SnapshotType::DiskAndMemory,
            size_bytes: 10737418240,
            is_current: false,
            parent_snapshot_ref: None,
        };

        let json = serde_json::to_string(&snap).expect("Serialization failed");
        let decoded: SnapshotRecord = serde_json::from_str(&json).expect("Deserialization failed");
        assert_eq!(decoded.name_label, "Test Snap");
        assert_eq!(decoded.snapshot_type, SnapshotType::DiskAndMemory);
    }
}


/// See [`ClusterState::vm_key`].
pub fn vm_link_key(pool_uuid: &str, vm_uuid: &str) -> String {
    if vm_uuid.starts_with("pve-") {
        format!("{}/{}", pool_uuid, vm_uuid)
    } else {
        vm_uuid.to_string()
    }
}

/// A Proxmox VM key without its cluster (written by 0.9.29/0.9.30 builds):
/// it may name a VM of any cluster, so it is not used.
pub fn is_ambiguous_vm_key(k: &str) -> bool {
    k.starts_with("pve-") && !k.contains('/')
}

#[cfg(test)]
mod vm_key_tests {
    #[test]
    fn proxmox_vm_keys_include_the_cluster() {
        assert_eq!(super::vm_link_key("pve-cluster-a", "pve-qemu-100"), "pve-cluster-a/pve-qemu-100");
        assert_ne!(super::vm_link_key("pve-cluster-a", "pve-qemu-100"), super::vm_link_key("pve-cluster-b", "pve-qemu-100"));
        assert_eq!(super::vm_link_key("p", "1b2c-uuid"), "1b2c-uuid");
        assert!(super::is_ambiguous_vm_key("pve-qemu-100") && !super::is_ambiguous_vm_key("pve-cluster-a/pve-qemu-100"));
    }
}
