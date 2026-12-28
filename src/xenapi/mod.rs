#![allow(dead_code)]
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::Duration;

pub mod admin;
pub mod ha;
pub mod rrd;
pub mod transfer;
pub mod vm_settings;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub method: String,
    pub params: Vec<serde_json::Value>,
    pub id: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XenApiResponse {
    #[serde(rename = "Status")]
    pub status: String,
    #[serde(rename = "Value")]
    pub value: Option<serde_json::Value>,
    #[serde(rename = "ErrorDescription")]
    pub error_description: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: Option<String>,
    pub result: Option<serde_json::Value>,
    pub error: Option<serde_json::Value>,
    pub id: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub struct ConnectConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub allow_untrusted_certs: bool,
    /// Proxmox VE cluster/node instead of an XCP-ng / XenServer pool
    pub proxmox: bool,
    /// Current 2FA code (Proxmox TOTP), never saved
    pub otp: String,
}


/// What the New VM wizard asks for. Optional fields keep the template's value.
#[derive(Debug, Clone, Default)]
pub struct NewVmSpec {
    pub template_ref: String,
    /// Built-in template: VM.provision creates its disks, plus an empty DVD drive
    pub is_default_template: bool,
    pub name: String,
    pub description: String,
    /// Home server (affinity); empty: any host
    pub affinity: String,
    pub vcpus: Option<u32>,
    pub memory_bytes: Option<u64>,
    /// SR for the disks; empty: the template's / pool default SR
    pub sr_ref: String,
    pub sr_uuid: String,
    /// Full copy of the disks (VM.copy) instead of a fast clone
    pub full_copy: bool,
    /// Network for a first interface when the template has none
    pub network_ref: String,
    pub start: bool,
}

#[derive(Debug, Clone)]
pub enum XenCommand {
    Connect(ConnectConfig),
    Disconnect,
    RefreshRecords,
    /// Fetch RRD metrics of a host or VM from `host_address` (answered by `XenEvent::RrdData`)
    RrdFetch { key: String, host_address: String, uuid: String, is_host: bool, start: u64, interval: u64 },

    // VM Operations
    VmPower {
        vm_ref: String,
        action: String,
    },
    /// The same power action on several VMs, run in parallel
    VmPowerMany {
        vm_refs: Vec<String>,
        action: String,
    },
    VmCreate {
        name: String,
        description: String,
        vcpus: u32,
        memory_bytes: u64,
        host_ref: String,
        template_ref: Option<String>,
    },
    VmDestroy {
        vm_ref: String,
    },
    /// New VM from a template (custom or built-in), see [`NewVmSpec`]
    VmFromTemplate(Box<NewVmSpec>),
    /// Turn a halted VM into a template (VM.set_is_a_template)
    VmToTemplate {
        vm_ref: String,
    },
    /// New template from a snapshot (VM.clone of a snapshot is a template)
    TemplateFromSnapshot {
        snapshot_ref: String,
        name: String,
    },
    /// Delete a custom template and its own disks
    TemplateDestroy {
        vm_ref: String,
    },
    VmSnapshot {
        vm_ref: String,
        name: String,
    },
    VmCheckpoint {
        vm_ref: String,
        name: String,
    },
    VmRevertSnapshot {
        snapshot_ref: String,
    },
    VmDeleteSnapshot {
        snapshot_ref: String,
    },
    VmCloneSnapshot {
        snapshot_ref: String,
        new_name: String,
    },
    VmSetMemory {
        vm_ref: String,
        min_bytes: u64,
        max_bytes: u64,
    },
    VmUpdateProperties {
        vm_ref: String,
        name: String,
        description: String,
        vcpus: u32,
        host_affinity: Option<String>,
    },
    VmPoolMigrate {
        vm_ref: String,
        host_ref: String,
    },
    VmClone {
        vm_ref: String,
        new_name: String,
    },

    // Host Operations
    HostReboot {
        host_ref: String,
    },
    HostShutdown {
        host_ref: String,
    },
    HostEnable {
        host_ref: String,
    },
    HostDisable {
        host_ref: String,
    },
    HostDestroy {
        host_ref: String,
    },
    HostUpdateProperties {
        host_ref: String,
        name: String,
        description: String,
    },

    // Pool Operations
    PoolUpdateProperties {
        pool_ref: String,
        name: String,
        description: String,
        default_sr_ref: Option<String>,
    },

    // Storage Repository Operations
    SrScan {
        sr_ref: String,
    },
    SrScanAll,
    SrForget {
        sr_ref: String,
    },
    SrDestroy {
        sr_ref: String,
    },
    SrCreate {
        host_ref: String,
        name: String,
        description: String,
        sr_type: String,
        device_config: std::collections::HashMap<String, String>,
        size_bytes: u64,
    },

    // Virtual Disk (VDI) Operations
    VdiCreate {
        sr_ref: String,
        name: String,
        size_bytes: u64,
    },
    VdiDestroy {
        vdi_ref: String,
    },
    VdiResize {
        vdi_ref: String,
        new_size_bytes: u64,
    },
    VdiUpdate {
        vdi_ref: String,
        name: String,
        description: String,
    },

    /// Create a new VDI and attach it to a VM in one go: the VBD needs the
    /// real VDI reference returned by VDI.create.
    VdiCreateAndAttach {
        vm_ref: String,
        sr_ref: String,
        name: String,
        size_bytes: u64,
        userdevice: String,
        bootable: bool,
        mode: String,
    },

    // Virtual Block Device (VBD - Disk attached to VM) Operations
    VbdCreate {
        vm_ref: String,
        vdi_ref: String,
        userdevice: String,
        bootable: bool,
        mode: String,
        vbd_type: String,
    },
    VbdDestroy {
        vbd_ref: String,
    },
    VbdPlug {
        vbd_ref: String,
    },
    VbdUnplug {
        vbd_ref: String,
    },
    VbdSetBootable {
        vbd_ref: String,
        bootable: bool,
    },
    VbdSetMode {
        vbd_ref: String,
        mode: String,
    },
    VbdInsert {
        vbd_ref: String,
        vdi_ref: String,
    },
    VbdEject {
        vbd_ref: String,
    },

    // Physical Block Device (PBD - SR attached to Host) Operations
    PbdPlug {
        pbd_ref: String,
    },
    PbdUnplug {
        pbd_ref: String,
    },
    PbdCreate {
        host_ref: String,
        sr_ref: String,
        device_config: std::collections::HashMap<String, String>,
    },
    PbdDestroy {
        pbd_ref: String,
    },

    // Extended SR Operations
    SrIntroduce {
        uuid: String,
        name: String,
        description: String,
        sr_type: String,
        content_type: String,
        shared: bool,
    },
    SrUpdate {
        sr_ref: String,
        name: String,
        description: String,
        shared: bool,
    },

    // Pool Operations
    PoolSetName {
        pool_ref: String,
        name: String,
    },
    PoolEject {
        host_ref: String,
    },

    // Task Operations
    TaskCancel {
        task_ref: String,
    },

    // Console / Input
    SendCad {
        vm_ref: String,
    },

    // Network & Interface Operations
    VifCreate {
        vm_ref: String,
        network_ref: String,
        mac: String,
        mtu: u32,
        /// Proxmox VLAN tag (0 = none); XCP-ng ignores it (VLANs are networks)
        vlan: u16,
    },
    VifPlug {
        vif_ref: String,
    },
    VifUnplug {
        vif_ref: String,
    },
    VifDestroy {
        vif_ref: String,
    },
    VifUpdate {
        vif_ref: String,
        network_ref: String,
        mac: String,
        mtu: u32,
        qos_rate: String,
        /// Proxmox VLAN tag (0 = none)
        vlan: u16,
    },
    PifReconfigureIp {
        pif_ref: String,
        mode: String,
        ip: String,
        netmask: String,
        gateway: String,
        dns: String,
    },
    PifUpdate {
        pif_ref: String,
        network_ref: String,
        mtu: u32,
        mode: String,
        ip: String,
        netmask: String,
        gateway: String,
        dns: String,
    },
    PifScan {
        host_ref: String,
    },

    // High Availability
    HaComputeMax {
        /// VM ref -> restart priority; empty = current pool configuration
        config: Vec<(String, String)>,
        /// Request number: replies to older requests are ignored
        seq: u64,
    },
    HaEnable {
        pool_ref: String,
        heartbeat_sr: String,
        failures_to_tolerate: i64,
        vm_settings: Vec<ha::HaVmSetting>,
    },
    HaDisable,
    HaSetFailures {
        pool_ref: String,
        failures_to_tolerate: i64,
    },
    HaSetVmSettings {
        vm_settings: Vec<ha::HaVmSetting>,
    },

    // Proxmox VE only (answered with an error by the XAPI backend)
    PveAddDisk { vm_ref: String, sr_ref: String, size_gb: u32 },
    PveCreate(crate::pve::CreateSpec),
    PveBackupRun { vm_ref: String, storage: String },
    PveRestore { volid: String, node: String, storage: String, kind: String },
    PveBackupJobSave(crate::pve::extra::JobSpec),
    PveBackupJobDelete { id: String },
    /// Browse a backup on a Proxmox Backup Server storage (answered by `PveFiles`)
    PveFileList { node: String, storage: String, volid: String, filepath: String },
    /// Download a file (or a directory as .zip) from such a backup into `dest_dir`
    PveFileDownload { node: String, storage: String, volid: String, filepath: String, name: String, is_dir: bool, dest_dir: std::path::PathBuf },
    /// Read for the Proxmox administration windows (answered by `PveData`)
    PveQuery(crate::pve::admin::Query),
    /// Write for the Proxmox administration windows (answered by `TaskCompleted`)
    PveCall(crate::pve::admin::Call),
    /// Upload an ISO / container template from this PC to a Proxmox storage
    PveUpload { node: String, storage: String, content: String, file: std::path::PathBuf },

    // XCP-ng administration window (answered with an error by the Proxmox backend)
    /// Read (answered by `XapiData`)
    XapiQuery(admin::Query),
    /// Write (answered by `TaskCompleted`, then the pool records and `requery` are reloaded)
    XapiCall(admin::Call),
}

#[derive(Debug, Clone)]
pub enum XenEvent {
    Connected {
        session_id: String,
        address: String,
        is_slave_redirected: bool,
        /// JSON-RPC endpoint of the pool master (used for cross-pool transfers)
        api_url: String,
    },
    Disconnected,
    /// The pool / cluster stopped answering (after `LINK_ATTEMPTS` failed checks); the worker keeps retrying
    ConnectionLost(String),
    /// The session expired and the server refused to open a new one (why); no more attempts until
    /// the user connects again
    LoginRefused(String),
    /// A lost pool / cluster answers again
    ConnectionRestored,
    HaMaxFailures(u64, Result<i64, String>),
    ConnectionFailed(String),
    RecordsUpdated {
        pool: Option<crate::model::PoolRecord>,
        hosts: Vec<crate::model::HostRecord>,
        vms: Vec<crate::model::VmRecord>,
        srs: Vec<crate::model::SrRecord>,
        networks: Vec<crate::model::NetworkRecord>,
        pifs: Vec<crate::model::PifRecord>,
        vifs: Vec<crate::model::VifRecord>,
        vbds: Vec<crate::model::VbdRecord>,
        vdis: Vec<crate::model::VdiRecord>,
        pbds: Vec<crate::model::PbdRecord>,
        tasks: Vec<crate::model::TaskRecord>,
        snapshots: Vec<crate::model::SnapshotRecord>,
    },
    /// How far a `VmPower` / `VmPowerMany` command got on one VM
    PowerProgress { vm_ref: String, action: String, stage: crate::model::PowerStage },
    TaskCompleted {
        task_name: String,
        success: bool,
        message: String,
    },
    Error(String),
    RrdData { key: String, interval: u64, points: Result<Vec<rrd::RrdPoint>, String> },
    /// Proxmox-only data, sent after each Proxmox RecordsUpdated
    PveExtra(Box<crate::pve::Extra>),
    /// Entries of `filepath` in backup `volid`
    PveFiles { volid: String, filepath: String, entries: Result<Vec<crate::pve::extra::FileEntry>, String> },
    /// Answer to a `PveQuery`
    PveData { key: String, data: Result<serde_json::Value, String> },
    /// Answer to a `XapiQuery`
    XapiData { key: String, data: Result<serde_json::Value, String> },
}

pub struct XenClient {
    cmd_tx: Sender<XenCommand>,
    event_rx: Receiver<XenEvent>,
}

impl XenClient {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = channel::<XenCommand>();
        let (event_tx, event_rx) = channel::<XenEvent>();

        thread::spawn(move || {
            worker_loop(cmd_rx, event_tx);
        });

        Self { cmd_tx, event_rx }
    }

    pub fn send(&self, cmd: XenCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn poll_events(&self) -> Vec<XenEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            events.push(event);
        }
        events
    }
}

fn worker_loop(cmd_rx: Receiver<XenCommand>, event_tx: Sender<XenEvent>) {
    let (ops_tx, ops_rx) = channel::<(XenCommand, String, String)>();
    let ops_events = event_tx.clone();
    thread::spawn(move || {
        while let Ok((cmd, sess, url)) = ops_rx.recv() {
            handle_op(cmd, &sess, &url, &ops_events);
        }
    });
    let mut _current_config: Option<ConnectConfig> = None;
    let mut working_url: Option<String> = None;
    let mut session_ref: Option<String> = None;
    let mut req_counter = 1u64;
    // Command handed back by the Proxmox backend (a new Connect)
    let mut pending: Option<XenCommand> = None;
    // Reachability of the connected pool
    let mut link = LinkWatch::default();

    loop {
        // Heartbeat timeout: check incoming commands or refresh records every 3 seconds
        let next = match pending.take() {
            Some(c) => Ok(c),
            None => cmd_rx.recv_timeout(Duration::from_millis(3000)),
        };
        match next {
            Ok(XenCommand::Connect(config)) => {
                link = LinkWatch::default();
                // Reconnect: close the previous session instead of leaking it on the server.
                if let (Some(sess), Some(url)) = (session_ref.take(), working_url.take()) {
                    req_counter += 1;
                    let _ = execute_call_smart(&url, "session.logout", vec![serde_json::Value::String(sess)], req_counter);
                }
                if config.proxmox {
                    // The Proxmox backend owns the worker until Disconnect or a new Connect.
                    _current_config = None;
                    pending = crate::pve::run(config, &cmd_rx, &event_tx);
                    continue;
                }
                _current_config = Some(config.clone());
                let target_host = config.host.clone();
                let port = config.port;

                // XenAPI session.login_with_password with fallback handling
                match attempt_login(&target_host, port, &config.username, &config.password, config.allow_untrusted_certs, req_counter) {
                    Ok((sess, url)) => {
                        req_counter += 1;
                        session_ref = Some(sess.clone());
                        working_url = Some(url.clone());
                        let _ = event_tx.send(XenEvent::Connected {
                            session_id: sess.clone(),
                            address: format!("{}:{}", target_host, port),
                            is_slave_redirected: false,
                            api_url: url.clone(),
                        });

                        // Immediately fetch live infrastructure records from XCP-ng server
                        fetch_and_dispatch_records(&url, &sess, &mut req_counter, &event_tx);
                    }
                    Err(LoginError::HostIsSlave(master_ip)) => {
                        // XenAPI HOST_IS_SLAVE redirection
                        let redirected_host = master_ip.clone();
                        match attempt_login(&redirected_host, port, &config.username, &config.password, config.allow_untrusted_certs, req_counter + 1) {
                            Ok((sess, url)) => {
                                req_counter += 2;
                                session_ref = Some(sess.clone());
                                working_url = Some(url.clone());
                                let _ = event_tx.send(XenEvent::Connected {
                                    session_id: sess.clone(),
                                    address: format!("{}:{} (Redirected to Pool Master)", redirected_host, port),
                                    is_slave_redirected: true,
                                    api_url: url.clone(),
                                });

                                // Immediately fetch live infrastructure records from Pool Master
                                fetch_and_dispatch_records(&url, &sess, &mut req_counter, &event_tx);
                            }
                            Err(e) => {
                                let _ = event_tx.send(XenEvent::ConnectionFailed(format!(
                                    "Failed connecting to redirected Pool Master {}: {}", redirected_host, e
                                )));
                            }
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(XenEvent::ConnectionFailed(format!("Login failed: {}", e)));
                    }
                }
            }
            Ok(XenCommand::Disconnect) => {
                link = LinkWatch::default();
                if let (Some(sess), Some(url)) = (&session_ref, &working_url) {
                    let _ = execute_call_smart(url, "session.logout", vec![serde_json::Value::String(sess.clone())], req_counter);
                    req_counter += 1;
                }
                session_ref = None;
                working_url = None;
                _current_config = None;
                let _ = event_tx.send(XenEvent::Disconnected);
            }
            Ok(XenCommand::RefreshRecords) => {
                if let (Some(sess), Some(url)) = (&session_ref, &working_url) {
                    fetch_and_dispatch_records(url, sess, &mut req_counter, &event_tx);
                }
            }
            Ok(cmd @ (XenCommand::VmPower { .. } | XenCommand::VmPowerMany { .. })) => {
                // Power commands never wait behind other operations: a start must not queue
                // after a migration, nor a forced shutdown after the clean one that hangs.
                match (&session_ref, &working_url) {
                    (Some(sess), Some(url)) => {
                        let (sess, url, events) = (sess.clone(), url.clone(), event_tx.clone());
                        thread::spawn(move || handle_op(cmd, &sess, &url, &events));
                    }
                    _ => power_not_sent(cmd, &event_tx),
                }
            }
            Ok(cmd) => {
                // Every other pool operation runs on this worker's ops thread, in order, so
                // a long task (migration, shutdown, SR) never blocks the 3 s refresh.
                match (&session_ref, &working_url) {
                    (Some(sess), Some(url)) => {
                        let _ = ops_tx.send((cmd, sess.clone(), url.clone()));
                    }
                    _ => not_sent(cmd, &event_tx),
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // Heartbeat every 3 s: reload the records, which also checks that the pool answers.
                if let (Some(sess), Some(url)) = (session_ref.clone(), working_url.clone()) {
                    // While lost, a quick TCP check first avoids waiting for long timeouts
                    let r = if link.is_lost() && !reachable(&url) {
                        Err("host not reachable".to_string())
                    } else {
                        try_fetch_and_dispatch(&url, &sess, &mut req_counter, &event_tx)
                    };
                    let r = match r {
                        // xapi restarted or the session expired: log in again with the saved settings
                        Err(e) if e.contains("SESSION_INVALID") => match _current_config.as_ref().map(|c| relogin(c, req_counter)) {
                            Some(Ok((s, u))) => {
                                req_counter += 2;
                                session_ref = Some(s.clone());
                                working_url = Some(u.clone());
                                try_fetch_and_dispatch(&u, &s, &mut req_counter, &event_tx)
                            }
                            // Trying again every 3 s would only pile up failed logins on the server
                            Some(Err(LoginError::AuthFailed(_))) => {
                                session_ref = None;
                                working_url = None;
                                let _ = event_tx.send(XenEvent::LoginRefused("the server refused user name or password".into()));
                                continue;
                            }
                            Some(Err(le)) => Err(format!("session expired, login failed: {}", le)),
                            None => Err(e),
                        },
                        r => r,
                    };
                    match r {
                        Ok(()) => {
                            if let Some(ev) = link.ok() {
                                let _ = event_tx.send(ev);
                            }
                        }
                        Err(e) => {
                            if let Some(ev) = link.failed(&e) {
                                let _ = event_tx.send(ev);
                            } else if !link.is_lost() {
                                let _ = event_tx.send(XenEvent::Error(format!(
                                    "Pool did not answer (check {} of {}): {}",
                                    link.failures(),
                                    LINK_ATTEMPTS,
                                    e
                                )));
                            }
                        }
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }
}

/// A command arrived while no pool is connected.
pub(crate) fn not_sent(cmd: XenCommand, event_tx: &Sender<XenEvent>) {
    match cmd {
        XenCommand::HaComputeMax { seq, .. } => {
            let _ = event_tx.send(XenEvent::HaMaxFailures(seq, Err("pool not connected".into())));
        }
        cmd => power_not_sent(cmd, event_tx),
    }
}

/// A power command arrived while no pool is connected.
fn power_not_sent(cmd: XenCommand, event_tx: &Sender<XenEvent>) {
    let (refs, action) = match cmd {
        XenCommand::VmPower { vm_ref, action } => (vec![vm_ref], action),
        XenCommand::VmPowerMany { vm_refs, action } => (vm_refs, action),
        _ => return,
    };
    for vm_ref in refs {
        let stage = crate::model::PowerStage::Failed("pool not connected".into());
        let _ = event_tx.send(XenEvent::PowerProgress { vm_ref, action: action.clone(), stage });
    }
}

/// Run one power action as a server task and report each step of it.
fn power_exec(url: &str, sess: &str, vm_ref: &str, action: &str, req_id: u64, event_tx: &Sender<XenEvent>) -> Result<(), String> {
    use crate::model::PowerStage;
    let report = |stage: PowerStage| {
        let _ = event_tx.send(XenEvent::PowerProgress { vm_ref: vm_ref.to_string(), action: action.to_string(), stage });
    };
    let (method, params) = power_call(action, sess, vm_ref);
    let mut req = req_id;
    let r = call_async_wait_reporting(
        url,
        sess,
        &mut req,
        &format!("Async.{}", method),
        params.into_iter().skip(1).collect(), // the session is added by the callee
        LONG_TASK_TIMEOUT_SECS,
        &|| false,
        &|| report(PowerStage::Accepted),
    );
    report(match &r {
        Ok(_) => PowerStage::Done,
        Err(e) => PowerStage::Failed(e.clone()),
    });
    r.map(|_| ())
}

/// Execute one pool operation (runs on the worker's ops thread).
fn handle_op(cmd: XenCommand, sess: &String, url: &String, event_tx: &Sender<XenEvent>) {
    let mut req_counter: u64 = 1_000_000;
    match cmd {
            XenCommand::RrdFetch { key, host_address, uuid, is_host, start, interval } => {
                let u = rrd::build_url(&host_address, sess, start, interval, is_host, &uuid);
                let points = crate::net::get_text(&u, 20).and_then(|b| rrd::parse_rrd_updates(&b, is_host));
                let _ = event_tx.send(XenEvent::RrdData { key, interval, points });
            }
            XenCommand::VmPower { vm_ref, action } => {
                req_counter += 1;
                match power_exec(url, sess, &vm_ref, &action, req_counter, event_tx) {
                    Ok(()) => {
                        let _ = event_tx.send(XenEvent::TaskCompleted {
                            task_name: format!("VM.{}", action),
                            success: true,
                            message: format!("Operation '{}' on VM {} executed successfully", action, vm_ref),
                        });
                        fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                    }
                    Err(e) => {
                        let _ = event_tx.send(XenEvent::Error(format!("VM action '{}' failed: {}", action, e)));
                    }
                }
            }
            XenCommand::VmPowerMany { vm_refs, action } => {
                // XAPI power calls block until done: run them in parallel, a few at a time
                const PARALLEL: usize = 6;
                let base = req_counter;
                let results: Vec<(String, Result<(), String>)> = std::thread::scope(|scope| {
                    let mut out = Vec::new();
                    for (ci, chunk) in vm_refs.chunks(PARALLEL).enumerate() {
                        let handles: Vec<_> = chunk
                            .iter()
                            .enumerate()
                            .map(|(i, vm_ref)| {
                                let action = action.as_str();
                                let id = base + 1 + (ci * PARALLEL + i) as u64;
                                scope.spawn(move || {
                                    (vm_ref.clone(), power_exec(url, sess, vm_ref, action, id, event_tx))
                                })
                            })
                            .collect();
                        for h in handles {
                            if let Ok(r) = h.join() {
                                out.push(r);
                            }
                        }
                    }
                    out
                });
                req_counter += vm_refs.len() as u64;
                let failed: Vec<String> = results.iter().filter_map(|(r, res)| res.as_ref().err().map(|e| format!("{}: {}", r, e))).collect();
                let _ = event_tx.send(XenEvent::TaskCompleted {
                    task_name: format!("VM.{}", action),
                    success: failed.is_empty(),
                    message: if failed.is_empty() {
                        format!("'{}' completed on {} VMs", action, results.len())
                    } else {
                        format!("'{}' completed on {} of {} VMs; failed: {}", action, results.len() - failed.len(), results.len(), failed.join("; "))
                    },
                });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VmCreate { name, description, vcpus, memory_bytes, host_ref, template_ref } => {
                {
                    req_counter += 1;
                    let (method, params) = if let Some(tmpl) = template_ref {
                        ("VM.clone", vec![
                            serde_json::Value::String(sess.clone()),
                            serde_json::Value::String(tmpl),
                            serde_json::Value::String(name.clone()),
                        ])
                    } else {
                        let mut rec = serde_json::Map::new();
                        rec.insert("name_label".into(), serde_json::Value::String(name.clone()));
                        rec.insert("name_description".into(), serde_json::Value::String(description.clone()));
                        rec.insert("VCPUs_at_startup".into(), serde_json::Value::String(vcpus.to_string()));
                        rec.insert("VCPUs_max".into(), serde_json::Value::String(vcpus.to_string()));
                        rec.insert("memory_static_max".into(), serde_json::Value::String(memory_bytes.to_string()));
                        rec.insert("memory_dynamic_max".into(), serde_json::Value::String(memory_bytes.to_string()));
                        rec.insert("memory_dynamic_min".into(), serde_json::Value::String((memory_bytes / 2).to_string()));
                        rec.insert("memory_static_min".into(), serde_json::Value::String((memory_bytes / 4).to_string()));
                        rec.insert("affinity".into(), serde_json::Value::String(host_ref));
                        rec.insert("actions_after_shutdown".into(), serde_json::Value::String("destroy".into()));
                        rec.insert("actions_after_reboot".into(), serde_json::Value::String("restart".into()));
                        rec.insert("actions_after_crash".into(), serde_json::Value::String("restart".into()));
                        ("VM.create", vec![
                            serde_json::Value::String(sess.clone()),
                            serde_json::Value::Object(rec),
                        ])
                    };

                    match execute_call_smart(url, method, params, req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.create".into(),
                                success: true,
                                message: format!("Created virtual machine '{}'", name),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.create failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmFromTemplate(spec) => {
                let message = vm_from_template(url, sess, &spec, &mut req_counter);
                let (success, message) = match message {
                    Ok(m) => (true, m),
                    Err(m) => (false, m),
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "VM.create".into(), success, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VmToTemplate { vm_ref } => {
                req_counter += 1;
                let r = execute_call(url, "VM.set_is_a_template", vec![s(sess), s(&vm_ref), serde_json::Value::Bool(true)], req_counter);
                let (success, message) = match r {
                    Ok(_) => (true, "VM converted to template".to_string()),
                    Err(e) => (false, format!("Not converted to template: {}", e)),
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "VM.set_is_a_template".into(), success, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::TemplateFromSnapshot { snapshot_ref, name } => {
                req_counter += 1;
                let r = execute_call_smart(url, "VM.clone", vec![s(sess), s(&snapshot_ref), s(&name)], req_counter);
                let (success, message) = match r {
                    Ok(v) => {
                        let tpl = v.as_str().unwrap_or("").to_string();
                        req_counter += 1;
                        let _ = execute_call(url, "VM.set_name_description", vec![s(sess), s(&tpl), s("Template created from a snapshot")], req_counter);
                        (true, format!("Template '{}' created from the snapshot", name))
                    }
                    Err(e) => (false, format!("Template '{}' not created: {}", name, e)),
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "VM.clone".into(), success, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::TemplateDestroy { vm_ref } => {
                let (success, message) = match template_destroy(url, sess, &vm_ref, &mut req_counter) {
                    Ok(m) => (true, m),
                    Err(m) => (false, m),
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "VM.destroy".into(), success, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VmDestroy { vm_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VM.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vm_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.destroy".into(),
                                success: true,
                                message: format!("Destroyed VM {}", vm_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmSnapshot { vm_ref, name } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VM.snapshot", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vm_ref.clone()), serde_json::Value::String(name.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.snapshot".into(),
                                success: true,
                                message: format!("Snapshot '{}' created for VM {}", name, vm_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.snapshot failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmCheckpoint { vm_ref, name } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VM.checkpoint", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vm_ref.clone()), serde_json::Value::String(name.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.checkpoint".into(),
                                success: true,
                                message: format!("Checkpoint with memory '{}' created for VM {}", name, vm_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.checkpoint failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmRevertSnapshot { snapshot_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VM.revert", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(snapshot_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.revert".into(),
                                success: true,
                                message: format!("VM successfully reverted to snapshot {}", snapshot_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.revert failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmDeleteSnapshot { snapshot_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VM.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(snapshot_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.destroy".into(),
                                success: true,
                                message: format!("Snapshot {} deleted successfully", snapshot_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.destroy (snapshot) failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmCloneSnapshot { snapshot_ref, new_name } => {
                // A snapshot is a template, and so is its clone: turn it into a VM.
                req_counter += 1;
                let r = execute_call_smart(url, "VM.clone", vec![s(sess), s(&snapshot_ref), s(&new_name)], req_counter)
                    .and_then(|v| {
                        let vm = v.as_str().unwrap_or("").to_string();
                        req_counter += 1;
                        execute_call(url, "VM.provision", vec![s(sess), s(&vm)], req_counter)?;
                        req_counter += 1;
                        execute_call(url, "VM.set_is_a_template", vec![s(sess), s(&vm), serde_json::Value::Bool(false)], req_counter)
                    });
                let (success, message) = match r {
                    Ok(_) => (true, format!("VM '{}' created from the snapshot", new_name)),
                    Err(e) => (false, format!("VM '{}' not created from the snapshot: {}", new_name, e)),
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "VM.clone".into(), success, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VmSetMemory { vm_ref, min_bytes, max_bytes } => {
                {
                    req_counter += 1;
                    match execute_call_smart(
                        url,
                        "VM.set_memory_dynamic_range",
                        vec![
                            serde_json::Value::String(sess.clone()),
                            serde_json::Value::String(vm_ref.clone()),
                            serde_json::Value::String(min_bytes.to_string()),
                            serde_json::Value::String(max_bytes.to_string()),
                        ],
                        req_counter,
                    ) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.set_memory_dynamic_range".into(),
                                success: true,
                                message: format!("Updated dynamic memory for VM {}", vm_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.set_memory_dynamic_range failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmPoolMigrate { vm_ref, host_ref } => {
                // Running VM: live migration. Halted VM: nothing to migrate, set its home server.
                req_counter += 1;
                let power = execute_call_smart(
                    url,
                    "VM.get_power_state",
                    vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vm_ref.clone())],
                    req_counter,
                )
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
                req_counter += 1;
                let (task_name, result) = if power == "Halted" {
                    (
                        "VM.set_affinity",
                        execute_call_smart(
                            url,
                            "VM.set_affinity",
                            vec![
                                serde_json::Value::String(sess.clone()),
                                serde_json::Value::String(vm_ref.clone()),
                                serde_json::Value::String(host_ref.clone()),
                            ],
                            req_counter,
                        )
                        .map(|_| "VM is halted: home server set to the target host".to_string()),
                    )
                } else {
                    (
                        "VM.pool_migrate",
                        execute_call_smart(
                            url,
                            "VM.pool_migrate",
                            vec![
                                serde_json::Value::String(sess.clone()),
                                serde_json::Value::String(vm_ref.clone()),
                                serde_json::Value::String(host_ref.clone()),
                                serde_json::Value::Object(serde_json::Map::new()),
                            ],
                            req_counter,
                        )
                        .map(|_| "Live migration completed".to_string()),
                    )
                };
                let (success, message) = match result {
                    Ok(m) => (true, m),
                    Err(e) => (false, format!("{} failed: {}", task_name, e)),
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task_name.into(), success, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VmClone { vm_ref, new_name } => {
                {
                    req_counter += 1;
                    match execute_call_smart(
                        url,
                        "VM.clone",
                        vec![
                            serde_json::Value::String(sess.clone()),
                            serde_json::Value::String(vm_ref.clone()),
                            serde_json::Value::String(new_name.clone()),
                        ],
                        req_counter,
                    ) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.clone".into(),
                                success: true,
                                message: format!("VM '{}' cloned successfully in pool", new_name),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.clone failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::HostReboot { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "host.reboot", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "host.reboot".into(),
                                success: true,
                                message: format!("Host {} reboot command accepted", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("host.reboot failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::HostShutdown { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "host.shutdown", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "host.shutdown".into(),
                                success: true,
                                message: format!("Host {} shutdown command accepted", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("host.shutdown failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::HostEnable { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "host.enable", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "host.enable".into(),
                                success: true,
                                message: format!("Host {} enabled", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("host.enable failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::HostDisable { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "host.disable", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "host.disable".into(),
                                success: true,
                                message: format!("Host {} placed in Maintenance Mode", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("host.disable failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::HostDestroy { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "host.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "host.destroy".into(),
                                success: true,
                                message: format!("Removed host {}", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("host.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SrScan { sr_ref } => {
                {
                    req_counter += 1;
                    let params = vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(sr_ref)];
                    match execute_call_smart(url, "SR.scan", params, req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "SR.scan".into(),
                                success: true,
                                message: "Storage repository scan dispatched".into(),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("SR.scan failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SrScanAll => {
                {
                    req_counter += 1;
                    if let Ok(serde_json::Value::Object(map)) = execute_call_smart(url, "SR.get_all_records", vec![serde_json::Value::String(sess.clone())], req_counter) {
                        for (sr_k, _) in map {
                            req_counter += 1;
                            let _ = execute_call_smart(url, "SR.scan", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(sr_k)], req_counter);
                        }
                    }
                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "SR.scan_all".into(),
                        success: true,
                        message: "All storage repositories scanned".into(),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::SrForget { sr_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "SR.forget", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(sr_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "SR.forget".into(),
                                success: true,
                                message: format!("Forgot Storage Repository {}", sr_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("SR.forget failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SrDestroy { sr_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "SR.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(sr_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "SR.destroy".into(),
                                success: true,
                                message: format!("Destroyed Storage Repository {}", sr_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("SR.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SrCreate { host_ref, name, description, sr_type, device_config, size_bytes } => {
                {
                    req_counter += 1;
                    let dev_cfg = serde_json::to_value(device_config).unwrap_or(serde_json::json!({}));
                    let params = vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(host_ref),
                        dev_cfg,
                        serde_json::Value::String(size_bytes.to_string()),
                        serde_json::Value::String(name.clone()),
                        serde_json::Value::String(description),
                        serde_json::Value::String(sr_type),
                        serde_json::Value::String("user".into()),
                        serde_json::Value::Bool(true),
                        serde_json::json!({}),
                    ];
                    match execute_call_smart(url, "SR.create", params, req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "SR.create".into(),
                                success: true,
                                message: format!("Created storage repository '{}'", name),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("SR.create failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VdiCreate { sr_ref, name, size_bytes } => {
                {
                    req_counter += 1;
                    let mut rec = serde_json::Map::new();
                    rec.insert("name_label".into(), serde_json::Value::String(name.clone()));
                    rec.insert("name_description".into(), serde_json::Value::String("Created by inXpire Hypervisor Control".into()));
                    rec.insert("SR".into(), serde_json::Value::String(sr_ref));
                    rec.insert("virtual_size".into(), serde_json::Value::String(size_bytes.to_string()));
                    rec.insert("type".into(), serde_json::Value::String("user".into()));
                    rec.insert("sharable".into(), serde_json::Value::Bool(false));
                    rec.insert("read_only".into(), serde_json::Value::Bool(false));

                    match execute_call_smart(url, "VDI.create", vec![serde_json::Value::String(sess.clone()), serde_json::Value::Object(rec)], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VDI.create".into(),
                                success: true,
                                message: format!("Created virtual disk '{}'", name),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VDI.create failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VdiDestroy { vdi_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VDI.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vdi_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VDI.destroy".into(),
                                success: true,
                                message: format!("Destroyed virtual disk {}", vdi_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VDI.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VdiResize { vdi_ref, new_size_bytes } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VDI.resize", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vdi_ref.clone()),
                        serde_json::Value::String(new_size_bytes.to_string()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VDI.resize".into(),
                                success: true,
                                message: format!("Resized virtual disk {} to {} bytes", vdi_ref, new_size_bytes),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VDI.resize failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VdiUpdate { vdi_ref, name, description } => {
                {
                    req_counter += 1;
                    let _ = execute_call_smart(url, "VDI.set_name_label", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vdi_ref.clone()),
                        serde_json::Value::String(name.clone()),
                    ], req_counter);
                    req_counter += 1;
                    let _ = execute_call_smart(url, "VDI.set_name_description", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vdi_ref.clone()),
                        serde_json::Value::String(description),
                    ], req_counter);
                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "VDI.update".into(),
                        success: true,
                        message: format!("Updated virtual disk '{}'", name),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::VdiCreateAndAttach { vm_ref, sr_ref, name, size_bytes, userdevice, bootable, mode } => {
                let task = "VBD.create";
                fn s(v: &str) -> serde_json::Value { serde_json::Value::String(v.to_string()) }
                req_counter += 1;
                let vdi_rec = serde_json::json!({
                    "name_label": name,
                    "name_description": "Created by inXpire Hypervisor Control",
                    "SR": sr_ref,
                    "virtual_size": size_bytes.to_string(),
                    "type": "user",
                    "sharable": false,
                    "read_only": false,
                    "other_config": {}
                });
                let vdi_ref = match execute_call_smart(url, "VDI.create", vec![s(sess), vdi_rec], req_counter) {
                    Ok(v) => v.as_str().unwrap_or("").to_string(),
                    Err(e) => {
                        let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: false, message: format!("Disk '{}' not created: {}", name, e) });
                        return;
                    }
                };
                if !vdi_ref.starts_with("OpaqueRef:") || vdi_ref == "OpaqueRef:NULL" {
                    let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: false, message: format!("Disk '{}': VDI.create returned no reference", name) });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                    return;
                }
                req_counter += 1;
                let vbd_rec = serde_json::json!({
                    "VM": vm_ref,
                    "VDI": vdi_ref,
                    "userdevice": userdevice,
                    "bootable": bootable,
                    "mode": mode,
                    "type": "Disk",
                    "unpluggable": true,
                    "empty": false,
                    "other_config": {},
                    "qos_algorithm_type": "",
                    "qos_algorithm_params": {}
                });
                let vbd_ref = match execute_call_smart(url, "VBD.create", vec![s(sess), vbd_rec], req_counter) {
                    Ok(v) => v.as_str().unwrap_or("").to_string(),
                    Err(e) => {
                        // Do not leave an orphan disk on the SR.
                        req_counter += 1;
                        let cleanup = match execute_call_smart(url, "VDI.destroy", vec![s(sess), s(&vdi_ref)], req_counter) {
                            Ok(_) => "the new disk was removed again".to_string(),
                            Err(e2) => format!("the new disk is left unattached on the SR ({})", e2),
                        };
                        let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: false, message: format!("Disk '{}' not attached: {}; {}", name, e, cleanup) });
                        fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        return;
                    }
                };
                // A running VM sees the disk only after VBD.plug.
                req_counter += 1;
                let running = execute_call(url, "VM.get_power_state", vec![s(sess), s(&vm_ref)], req_counter)
                    .ok()
                    .and_then(|v| v.as_str().map(|p| p.eq_ignore_ascii_case("Running")))
                    .unwrap_or(false);
                let message = if running {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.plug", vec![s(sess), s(&vbd_ref)], req_counter) {
                        Ok(_) => format!("Disk '{}' created and attached (position {})", name, userdevice),
                        Err(e) => format!("Disk '{}' created and attached (position {}); hot-plug failed, it appears after the next VM restart: {}", name, userdevice, e),
                    }
                } else {
                    format!("Disk '{}' created and attached (position {})", name, userdevice)
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: true, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VbdCreate { vm_ref, vdi_ref, userdevice, bootable, mode, vbd_type } => {
                {
                    req_counter += 1;
                    let is_empty = vdi_ref.is_empty();
                    let vbd_rec = serde_json::json!({
                        "VM": vm_ref,
                        "VDI": if is_empty { "OpaqueRef:NULL".to_string() } else { vdi_ref },
                        "userdevice": userdevice,
                        "bootable": bootable,
                        "mode": mode,
                        "type": vbd_type,
                        "unpluggable": true,
                        "empty": is_empty,
                        "other_config": {},
                        "qos_algorithm_type": "",
                        "qos_algorithm_params": {}
                    });
                    match execute_call_smart(url, "VBD.create", vec![serde_json::Value::String(sess.clone()), vbd_rec], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.create".into(),
                                success: true,
                                message: format!("Created and attached virtual disk to VM {}", vm_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.create failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdDestroy { vbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vbd_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.destroy".into(),
                                success: true,
                                message: format!("Detached/Destroyed VBD {}", vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdPlug { vbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.plug", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vbd_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.plug".into(),
                                success: true,
                                message: format!("Activated/Plugged VBD {}", vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.plug failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdUnplug { vbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.unplug", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vbd_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.unplug".into(),
                                success: true,
                                message: format!("Deactivated/Unplugged VBD {}", vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.unplug failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdSetBootable { vbd_ref, bootable } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.set_bootable", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vbd_ref.clone()),
                        serde_json::Value::Bool(bootable),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.set_bootable".into(),
                                success: true,
                                message: format!("Set bootable={} on VBD {}", bootable, vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.set_bootable failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdSetMode { vbd_ref, mode } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.set_mode", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vbd_ref.clone()),
                        serde_json::Value::String(mode.clone()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.set_mode".into(),
                                success: true,
                                message: format!("Set mode={} on VBD {}", mode, vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.set_mode failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdInsert { vbd_ref, vdi_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.insert", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vbd_ref.clone()),
                        serde_json::Value::String(vdi_ref.clone()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.insert".into(),
                                success: true,
                                message: format!("Inserted ISO {} into CD-ROM {}", vdi_ref, vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.insert failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VbdEject { vbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VBD.eject", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vbd_ref.clone()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VBD.eject".into(),
                                success: true,
                                message: format!("Ejected CD-ROM drive {}", vbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VBD.eject failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PbdPlug { pbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "PBD.plug", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pbd_ref.clone()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PBD.plug".into(),
                                success: true,
                                message: format!("Connected/Plugged Storage Adapter (PBD) {}", pbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PBD.plug failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PbdUnplug { pbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "PBD.unplug", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pbd_ref.clone()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PBD.unplug".into(),
                                success: true,
                                message: format!("Disconnected/Unplugged Storage Adapter (PBD) {}", pbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PBD.unplug failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PbdCreate { host_ref, sr_ref, device_config } => {
                {
                    req_counter += 1;
                    let pbd_rec = serde_json::json!({
                        "host": host_ref,
                        "SR": sr_ref,
                        "device_config": device_config,
                        "other_config": {}
                    });
                    match execute_call_smart(url, "PBD.create", vec![
                        serde_json::Value::String(sess.clone()),
                        pbd_rec,
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PBD.create".into(),
                                success: true,
                                message: format!("Created Physical Block Device connection to SR {}", sr_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PBD.create failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PbdDestroy { pbd_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "PBD.destroy", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pbd_ref.clone()),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PBD.destroy".into(),
                                success: true,
                                message: format!("Destroyed PBD connection {}", pbd_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PBD.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SrIntroduce { uuid, name, description, sr_type, content_type, shared } => {
                {
                    req_counter += 1;
                    let params = vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(uuid),
                        serde_json::Value::String(name.clone()),
                        serde_json::Value::String(description),
                        serde_json::Value::String(sr_type),
                        serde_json::Value::String(content_type),
                        serde_json::Value::Bool(shared),
                        serde_json::json!({}),
                    ];
                    match execute_call_smart(url, "SR.introduce", params, req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "SR.introduce".into(),
                                success: true,
                                message: format!("Introduced/Attached existing storage repository '{}'", name),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("SR.introduce failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SrUpdate { sr_ref, name, description, shared } => {
                {
                    req_counter += 1;
                    let _ = execute_call_smart(url, "SR.set_name_label", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(sr_ref.clone()),
                        serde_json::Value::String(name.clone()),
                    ], req_counter);
                    req_counter += 1;
                    let _ = execute_call_smart(url, "SR.set_name_description", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(sr_ref.clone()),
                        serde_json::Value::String(description),
                    ], req_counter);
                    req_counter += 1;
                    let _ = execute_call_smart(url, "SR.set_shared", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(sr_ref),
                        serde_json::Value::Bool(shared),
                    ], req_counter);
                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "SR.update".into(),
                        success: true,
                        message: format!("Updated storage repository '{}' properties", name),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::PoolSetName { pool_ref, name } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "pool.set_name_label", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(pool_ref), serde_json::Value::String(name.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "pool.set_name_label".into(),
                                success: true,
                                message: format!("Renamed pool to '{}'", name),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("pool.set_name_label failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PoolEject { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "pool.eject", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "pool.eject".into(),
                                success: true,
                                message: format!("Ejected host {} from pool", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("pool.eject failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::TaskCancel { task_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "task.cancel", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(task_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "task.cancel".into(),
                                success: true,
                                message: format!("Cancelled task {}", task_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("task.cancel failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::SendCad { vm_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VM.send_sysrq", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vm_ref.clone()), serde_json::Value::String("cad".into())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VM.send_sysrq".into(),
                                success: true,
                                message: format!("Dispatched Ctrl+Alt+Del to VM {}", vm_ref),
                            });
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VM.send_sysrq failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VifCreate { vm_ref, network_ref, mac, mtu, vlan: _ } => {
                fn s(v: &str) -> serde_json::Value { serde_json::Value::String(v.to_string()) }
                let task = "VIF.create";
                // XAPI needs a free device number: ask the VM which are allowed.
                req_counter += 1;
                let device = match execute_call(url, "VM.get_allowed_VIF_devices", vec![s(sess), s(&vm_ref)], req_counter) {
                    Ok(v) => {
                        let mut devs: Vec<u32> = v.as_array().map(|a| a.iter().filter_map(|d| d.as_str().and_then(|x| x.parse().ok())).collect()).unwrap_or_default();
                        devs.sort_unstable();
                        devs.first().map(|d| d.to_string())
                    }
                    Err(_) => None,
                };
                let Some(device) = device else {
                    let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: false, message: "Interface not created: the VM has no free network device slot".into() });
                    return;
                };
                req_counter += 1;
                // An empty MAC lets XAPI generate one.
                let rec = serde_json::json!({
                    "VM": vm_ref,
                    "network": network_ref,
                    "device": device,
                    "MAC": mac,
                    "MTU": mtu.to_string(),
                    "qos_algorithm_type": "",
                    "qos_algorithm_params": {},
                    "other_config": {}
                });
                let vif_ref = match execute_call_smart(url, "VIF.create", vec![s(sess), rec], req_counter) {
                    Ok(v) => v.as_str().unwrap_or("").to_string(),
                    Err(e) => {
                        let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: false, message: format!("Interface not created: {}", e) });
                        return;
                    }
                };
                // A running VM sees the interface only after VIF.plug.
                req_counter += 1;
                let running = execute_call(url, "VM.get_power_state", vec![s(sess), s(&vm_ref)], req_counter)
                    .ok()
                    .and_then(|v| v.as_str().map(|p| p.eq_ignore_ascii_case("Running")))
                    .unwrap_or(false);
                let message = if running {
                    req_counter += 1;
                    match execute_call_smart(url, "VIF.plug", vec![s(sess), s(&vif_ref)], req_counter) {
                        Ok(_) => format!("Interface {} created and connected", device),
                        Err(e) => format!("Interface {} created; hot-plug failed, it appears after the next VM restart: {}", device, e),
                    }
                } else {
                    format!("Interface {} created", device)
                };
                let _ = event_tx.send(XenEvent::TaskCompleted { task_name: task.into(), success: true, message });
                fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            }
            XenCommand::VifPlug { vif_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VIF.plug", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vif_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VIF.plug".into(),
                                success: true,
                                message: format!("Connected interface {}", vif_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VIF.plug failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VifUnplug { vif_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VIF.unplug", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vif_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VIF.unplug".into(),
                                success: true,
                                message: format!("Disconnected interface {}", vif_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VIF.unplug failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VifDestroy { vif_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "VIF.destroy", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(vif_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "VIF.destroy".into(),
                                success: true,
                                message: format!("Removed virtual interface {}", vif_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("VIF.destroy failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VifUpdate { vif_ref, network_ref, mac: _, mtu: _, qos_rate, vlan: _ } => {
                {
                    req_counter += 1;
                    let _ = execute_call_smart(url, "VIF.move", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vif_ref.clone()),
                        serde_json::Value::String(network_ref),
                    ], req_counter);

                    req_counter += 1;
                    let algo = if qos_rate == "Unlimited" || qos_rate.is_empty() { "" } else { "ratelimit" };
                    let _ = execute_call_smart(url, "VIF.set_qos_algorithm_type", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vif_ref.clone()),
                        serde_json::Value::String(algo.into()),
                    ], req_counter);

                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "VIF.update".into(),
                        success: true,
                        message: format!("Updated virtual network interface {}", vif_ref),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::PifReconfigureIp { pif_ref, mode, ip, netmask, gateway, dns } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "PIF.reconfigure_ip", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pif_ref.clone()),
                        serde_json::Value::String(mode),
                        serde_json::Value::String(ip),
                        serde_json::Value::String(netmask),
                        serde_json::Value::String(gateway),
                        serde_json::Value::String(dns),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PIF.reconfigure_ip".into(),
                                success: true,
                                message: format!("Reconfigured IP on interface {}", pif_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PIF.reconfigure_ip failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PifUpdate { pif_ref, network_ref: _, mtu: _, mode, ip, netmask, gateway, dns } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "PIF.reconfigure_ip", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pif_ref.clone()),
                        serde_json::Value::String(mode),
                        serde_json::Value::String(ip),
                        serde_json::Value::String(netmask),
                        serde_json::Value::String(gateway),
                        serde_json::Value::String(dns),
                    ], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PIF.update".into(),
                                success: true,
                                message: format!("Updated physical interface settings on {}", pif_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PIF.update failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::PifScan { host_ref } => {
                {
                    req_counter += 1;
                    match execute_call_smart(url, "PIF.scan", vec![serde_json::Value::String(sess.clone()), serde_json::Value::String(host_ref.clone())], req_counter) {
                        Ok(_) => {
                            let _ = event_tx.send(XenEvent::TaskCompleted {
                                task_name: "PIF.scan".into(),
                                success: true,
                                message: format!("Scanned physical network interfaces on host {}", host_ref),
                            });
                            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                        }
                        Err(e) => {
                            let _ = event_tx.send(XenEvent::Error(format!("PIF.scan failed: {}", e)));
                        }
                    }
                }
            }
            XenCommand::VmUpdateProperties { vm_ref, name, description, vcpus, host_affinity } => {
                {
                    req_counter += 1;
                    let _ = execute_call_smart(url, "VM.set_name_label", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vm_ref.clone()),
                        serde_json::Value::String(name.clone()),
                    ], req_counter);

                    req_counter += 1;
                    let _ = execute_call_smart(url, "VM.set_name_description", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vm_ref.clone()),
                        serde_json::Value::String(description),
                    ], req_counter);

                    req_counter += 1;
                    let vcpu_str = vcpus.to_string();
                    let _ = execute_call_smart(url, "VM.set_VCPUs_number_live", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vm_ref.clone()),
                        serde_json::Value::String(vcpu_str.clone()),
                    ], req_counter);

                    req_counter += 1;
                    let _ = execute_call_smart(url, "VM.set_VCPUs_at_startup", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(vm_ref.clone()),
                        serde_json::Value::String(vcpu_str.clone()),
                    ], req_counter);

                    if let Some(h_ref) = host_affinity {
                        req_counter += 1;
                        let _ = execute_call_smart(url, "VM.set_affinity", vec![
                            serde_json::Value::String(sess.clone()),
                            serde_json::Value::String(vm_ref.clone()),
                            serde_json::Value::String(h_ref),
                        ], req_counter);
                    }

                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "VM.set_properties".into(),
                        success: true,
                        message: format!("Updated properties for VM '{}' ({} vCPUs)", name, vcpus),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::HostUpdateProperties { host_ref, name, description } => {
                {
                    req_counter += 1;
                    let _ = execute_call_smart(url, "host.set_name_label", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(host_ref.clone()),
                        serde_json::Value::String(name.clone()),
                    ], req_counter);

                    req_counter += 1;
                    let _ = execute_call_smart(url, "host.set_name_description", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(host_ref.clone()),
                        serde_json::Value::String(description),
                    ], req_counter);

                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "host.set_properties".into(),
                        success: true,
                        message: format!("Updated properties for host '{}'", name),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::PoolUpdateProperties { pool_ref, name, description, default_sr_ref } => {
                {
                    req_counter += 1;
                    let _ = execute_call_smart(url, "pool.set_name_label", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pool_ref.clone()),
                        serde_json::Value::String(name.clone()),
                    ], req_counter);

                    req_counter += 1;
                    let _ = execute_call_smart(url, "pool.set_name_description", vec![
                        serde_json::Value::String(sess.clone()),
                        serde_json::Value::String(pool_ref.clone()),
                        serde_json::Value::String(description),
                    ], req_counter);

                    if let Some(sr_ref) = default_sr_ref {
                        req_counter += 1;
                        let _ = execute_call_smart(url, "pool.set_default_SR", vec![
                            serde_json::Value::String(sess.clone()),
                            serde_json::Value::String(pool_ref.clone()),
                            serde_json::Value::String(sr_ref),
                        ], req_counter);
                    }

                    let _ = event_tx.send(XenEvent::TaskCompleted {
                        task_name: "pool.set_properties".into(),
                        success: true,
                        message: format!("Updated pool properties for '{}'", name),
                    });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::HaComputeMax { config, seq } => {
                let r = ha::compute_max_failures(url, sess, &mut req_counter, &config);
                let _ = event_tx.send(XenEvent::HaMaxFailures(seq, r));
            }
            XenCommand::HaEnable { pool_ref, heartbeat_sr, failures_to_tolerate, vm_settings } => {
                {
                    let (success, message) =
                        match ha::enable(url, sess, &mut req_counter, &pool_ref, &heartbeat_sr, failures_to_tolerate, &vm_settings) {
                            Ok(w) if w.is_empty() => (true, format!("High Availability enabled (tolerates {} host failure(s))", failures_to_tolerate)),
                            Ok(w) => (true, format!("High Availability enabled with warnings: {}", w.join("; "))),
                            Err(e) => (false, format!("Enabling High Availability failed: {}", e)),
                        };
                    let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "pool.enable_ha".into(), success, message });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::HaDisable => {
                {
                    let (success, message) = match ha::disable(url, sess, &mut req_counter) {
                        Ok(()) => (true, "High Availability disabled".to_string()),
                        Err(e) => (false, format!("Disabling High Availability failed: {}", e)),
                    };
                    let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "pool.disable_ha".into(), success, message });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::HaSetFailures { pool_ref, failures_to_tolerate } => {
                {
                    let (success, message) = match ha::set_failures(url, sess, &mut req_counter, &pool_ref, failures_to_tolerate) {
                        Ok(()) => (true, format!("HA now tolerates {} host failure(s)", failures_to_tolerate)),
                        Err(e) => (false, format!("Setting HA failures to tolerate failed: {}", e)),
                    };
                    let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "pool.set_ha_host_failures_to_tolerate".into(), success, message });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
            XenCommand::HaSetVmSettings { vm_settings } => {
                {
                    let errors = ha::apply_vm_settings(url, sess, &mut req_counter, &vm_settings);
                    let (success, message) = if errors.is_empty() {
                        (true, format!("Updated HA protection for {} VM(s)", vm_settings.len()))
                    } else {
                        (false, format!("Some HA settings were rejected: {}", errors.join("; ")))
                    };
                    let _ = event_tx.send(XenEvent::TaskCompleted { task_name: "VM.set_ha_restart_priority".into(), success, message });
                    fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
                }
            }
        XenCommand::Connect(_) | XenCommand::Disconnect | XenCommand::RefreshRecords => {}
        XenCommand::PveAddDisk { .. }
        | XenCommand::PveCreate(_)
        | XenCommand::PveBackupRun { .. }
        | XenCommand::PveRestore { .. }
        | XenCommand::PveBackupJobSave(_)
        | XenCommand::PveBackupJobDelete { .. }
        | XenCommand::PveFileList { .. }
        | XenCommand::PveFileDownload { .. }
        | XenCommand::PveQuery(_)
        | XenCommand::PveCall(_)
        | XenCommand::PveUpload { .. } => {
            let _ = event_tx.send(XenEvent::Error("Proxmox-only operation sent to an XCP-ng pool".into()));
        }
        XenCommand::XapiQuery(q) => {
            run_xapi_query(url, sess, &q, &mut req_counter, event_tx);
        }
        XenCommand::XapiCall(call) => {
            let mut exec = |method: &str, params: Vec<serde_json::Value>| {
                req_counter += 1;
                execute_call_smart(url, method, params, req_counter)
            };
            let r = admin::run_call(&call, sess, &mut exec);
            let _ = event_tx.send(XenEvent::TaskCompleted {
                task_name: call.label.clone(),
                success: r.is_ok(),
                message: r.unwrap_or_else(|e| e),
            });
            fetch_and_dispatch_records(url, sess, &mut req_counter, event_tx);
            for q in &call.requery {
                run_xapi_query(url, sess, q, &mut req_counter, event_tx);
            }
        }
    }
}

/// Run one administration read and send its answer as `XapiData`.
fn run_xapi_query(url: &str, sess: &str, q: &admin::Query, req_counter: &mut u64, event_tx: &Sender<XenEvent>) {
    *req_counter += 1;
    let mut params = vec![serde_json::Value::String(sess.to_string())];
    params.extend(q.params.iter().cloned());
    let data = execute_call_smart(url, &q.method, params, *req_counter);
    let _ = event_tx.send(XenEvent::XapiData { key: q.key.clone(), data });
}

/// Pool members inherit the TLS policy of the login host, and their certificates
/// are pinned from what the (already trusted) master reports in `Certificate`
/// records, so consoles on other hosts do not need a separate confirmation.
fn sync_pool_tls_trust(base_url: &str, sess_val: &serde_json::Value, req_counter: &mut u64, hosts: &[crate::model::HostRecord]) {
    static DONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Ok(u) = crate::net::parse_url(base_url) else { return };
    let addrs: Vec<String> = hosts.iter().map(|h| h.address.clone()).filter(|a| !a.is_empty()).collect();
    crate::net::inherit_policy(&u.host, &addrs);

    {
        let mut done = DONE.lock().unwrap_or_else(|p| p.into_inner());
        if done.iter().any(|d| d == base_url) {
            return;
        }
        done.push(base_url.to_string());
    }
    *req_counter += 1;
    // Certificate class exists on XCP-ng 8.2+ / XenServer 8; older pools use the fallback below.
    let certs = match execute_call(base_url, "Certificate.get_all_records", vec![sess_val.clone()], *req_counter) {
        Ok(serde_json::Value::Object(certs)) => certs,
        _ => serde_json::Map::new(),
    };
    let mut entries = Vec::new();
    for (_, c) in certs {
        let kind = c.get("type").and_then(|v| v.as_str()).unwrap_or("host");
        if kind != "host" {
            continue;
        }
        let host_ref = c.get("host").and_then(|v| v.as_str()).unwrap_or("");
        let fp = c
            .get("fingerprint_sha256")
            .or_else(|| c.get("fingerprint"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Some(h) = hosts.iter().find(|h| h.opaque_ref == host_ref) {
            if !h.address.is_empty() && !fp.is_empty() {
                entries.push((h.address.clone(), u.port, fp.to_string()));
            }
        }
    }
    // Hosts without a Certificate record (older pools, or records not exposed):
    // ask the master for each host's server certificate.
    for h in hosts {
        if h.address.is_empty() || entries.iter().any(|(a, _, _)| *a == h.address) {
            continue;
        }
        *req_counter += 1;
        if let Ok(serde_json::Value::String(pem)) =
            execute_call(base_url, "host.get_server_certificate", vec![sess_val.clone(), serde_json::Value::String(h.opaque_ref.clone())], *req_counter)
        {
            if let Some(fp) = crate::net::fingerprint_from_pem(&pem) {
                entries.push((h.address.clone(), u.port, fp));
            }
        }
    }
    let added = crate::net::pin_from_master(&entries);
    eprintln!("[tls] pool {}: {} host certificate(s) reported by the master, {} newly pinned", u.host, entries.len(), added);
}

/// Failed checks in a row before a pool / cluster is shown as disconnected.
pub(crate) const LINK_ATTEMPTS: u32 = 3;

/// Tracks whether a connected pool / cluster still answers.
#[derive(Debug, Default)]
pub(crate) struct LinkWatch {
    failures: u32,
    lost: bool,
}

impl LinkWatch {
    pub(crate) fn is_lost(&self) -> bool {
        self.lost
    }

    /// A check succeeded: the event to send, if the link was lost.
    pub(crate) fn ok(&mut self) -> Option<XenEvent> {
        self.failures = 0;
        if self.lost {
            self.lost = false;
            Some(XenEvent::ConnectionRestored)
        } else {
            None
        }
    }

    /// A check failed: the event to send when this failure makes the link lost.
    pub(crate) fn failed(&mut self, reason: &str) -> Option<XenEvent> {
        self.failures += 1;
        if !self.lost && self.failures >= LINK_ATTEMPTS {
            self.lost = true;
            Some(XenEvent::ConnectionLost(format!("no answer to {} checks in a row ({})", self.failures, reason)))
        } else {
            None
        }
    }

    /// Failed checks so far (0 after a success).
    pub(crate) fn failures(&self) -> u32 {
        self.failures
    }
}

/// Quick TCP check of the host behind a JSON-RPC / REST URL (3 s).
pub(crate) fn reachable(url: &str) -> bool {
    crate::net::parse_url(url)
        .and_then(|u| crate::net::tcp_connect(&u.host, u.port, Duration::from_secs(3)))
        .is_ok()
}

fn fetch_and_dispatch_records(base_url: &str, session: &str, req_counter: &mut u64, event_tx: &Sender<XenEvent>) {
    let _ = try_fetch_and_dispatch(base_url, session, req_counter, event_tx);
}

/// Reload every record; Err when the pool did not answer (nothing is dispatched then).
fn try_fetch_and_dispatch(
    base_url: &str,
    session: &str,
    req_counter: &mut u64,
    event_tx: &Sender<XenEvent>,
) -> Result<(), String> {
    let sess_val = serde_json::Value::String(session.to_string());

    // 1. POOL
    *req_counter += 1;
    let pool_opt = match execute_call(base_url, "pool.get_all_records", vec![sess_val.clone()], *req_counter) {
        Ok(serde_json::Value::Object(map)) => {
            if let Some((k, v)) = map.into_iter().next() {
                Some(crate::model::PoolRecord {
                    opaque_ref: k,
                    uuid: parse_str(v.get("uuid"), ""),
                    name_label: parse_str(v.get("name_label"), "XCP-ng Pool"),
                    name_description: parse_str(v.get("name_description"), ""),
                    tags: parse_tags(v.get("tags")),
                    master_host_ref: parse_str(v.get("master"), ""),
                    default_sr_ref: parse_str(v.get("default_SR"), ""),
                    ha_enabled: v.get("ha_enabled").and_then(|b| b.as_bool()).unwrap_or(false),
                    ha_host_failures_to_tolerate: parse_i64(v.get("ha_host_failures_to_tolerate")),
                    ha_plan_exists_for: parse_i64(v.get("ha_plan_exists_for")),
                    ha_overcommitted: v.get("ha_overcommitted").and_then(|b| b.as_bool()).unwrap_or(false),
                    ha_statefiles: v
                        .get("ha_statefiles")
                        .and_then(|a| a.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default(),
                    backend: String::new(),
                })
            } else {
                None
            }
        }
        Ok(_) => None,
        // The pool did not answer: report it instead of showing stale data as current
        Err(e) => return Err(e),
    };

    let master_ref = pool_opt.as_ref().map(|p| p.master_host_ref.clone()).unwrap_or_default();

    // 2. HOST METRICS
    *req_counter += 1;
    let mut host_metrics_map: std::collections::HashMap<String, (u64, u64, bool)> = std::collections::HashMap::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "host_metrics.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (m_ref, m_val) in map {
            let total = parse_u64(m_val.get("memory_total"), 16 * 1024 * 1024 * 1024);
            let free = parse_u64(m_val.get("memory_free"), 8 * 1024 * 1024 * 1024);
            // the master's view: false when the host is off or stopped answering
            let live = m_val.get("live").and_then(|v| v.as_bool()).unwrap_or(true);
            host_metrics_map.insert(m_ref, (total, free, live));
        }
    }

    // Real host CPU load: average utilisation of the host's physical CPUs.
    *req_counter += 1;
    let mut host_cpu_load: std::collections::HashMap<String, (f64, u32)> = std::collections::HashMap::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "host_cpu.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (_, c) in map {
            let host = parse_str(c.get("host"), "");
            let util = c.get("utilisation").and_then(|u| u.as_f64().or_else(|| u.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0.0);
            let e = host_cpu_load.entry(host).or_insert((0.0, 0));
            e.0 += util;
            e.1 += 1;
        }
    }

    // 3. HOSTS
    *req_counter += 1;
    let mut hosts: Vec<crate::model::HostRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "host.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (h_ref, h_val) in map {
            let uuid = parse_str(h_val.get("uuid"), "");
            let name_label = parse_str(h_val.get("name_label"), "Host");
            let name_desc = parse_str(h_val.get("name_description"), "");
            let address = parse_str(h_val.get("address"), "");
            let enabled = h_val.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
            let is_master = h_ref == master_ref || h_val.get("is_master").and_then(|v| v.as_bool()).unwrap_or(false);

            let version = if let Some(sw) = h_val.get("software_version").and_then(|v| v.as_object()) {
                let prod = parse_str(sw.get("product_version"), "XCP-ng");
                let plat = parse_str(sw.get("platform_version"), "8.3.0");
                format!("XCP-ng {} (platform {})", prod, plat)
            } else {
                parse_str(h_val.get("software_version"), "XCP-ng 8.3.0")
            };

            let (cpu_count, cpu_model, cpu_speed) = if let Some(cpu_info) = h_val.get("cpu_info").and_then(|v| v.as_object()) {
                let cnt = parse_u32(cpu_info.get("cpu_count"), 8);
                let model = parse_str(cpu_info.get("modelname"), "Intel(R) Xeon(R) CPU");
                let speed = parse_u32(cpu_info.get("speed"), 2500);
                (cnt, model, speed)
            } else {
                (8, "Intel(R) Xeon(R) CPU".to_string(), 2500)
            };

            let metrics_ref = parse_str(h_val.get("metrics"), "");
            let (mem_total, mem_free, live) = host_metrics_map.get(&metrics_ref).copied().unwrap_or((0, 0, true));
            let cpu_load = host_cpu_load
                .get(&h_ref)
                .map(|(sum, n)| if *n > 0 { (*sum / *n as f64 * 100.0) as f32 } else { 0.0 })
                .unwrap_or(0.0);

            hosts.push(crate::model::HostRecord {
                opaque_ref: h_ref,
                uuid,
                name_label,
                name_description: name_desc,
                tags: parse_tags(h_val.get("tags")),
                address,
                version,
                is_master,
                enabled,
                live,
                cpu_count,
                cpu_model,
                cpu_speed_mhz: cpu_speed,
                memory_total_bytes: mem_total,
                memory_free_bytes: mem_free,
                cpu_usage_pct: cpu_load,
                dom0_ref: String::new(),
                dom0_console_url: String::new(),
            });
        }
    }

    // 3b. VM GUEST METRICS (IP and OS name)
    *req_counter += 1;
    // Addresses of each guest, with the number of their network card
    let mut guest_nics: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    let mut vm_nics: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    let mut vm_guest_metrics_map: std::collections::HashMap<String, (String, String, Vec<String>, String)> = std::collections::HashMap::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "VM_guest_metrics.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (gm_ref, gm_val) in map {
            let nics = guest_addresses(gm_val.get("networks"));
            let all_ips: Vec<String> = nics.iter().map(|(_, a)| a.clone()).collect();
            let ip = main_address(&all_ips);
            let os_name = if let Some(os) = gm_val.get("os_version").and_then(|o| o.as_object()) {
                parse_str(os.get("name"), "")
            } else {
                String::new()
            };
            guest_nics.insert(gm_ref.clone(), nics);
            vm_guest_metrics_map.insert(gm_ref, (ip, os_name, all_ips, agent_version(&gm_val)));
        }
    }

    // 3c. CONSOLES (RFB / VNC URLs)
    *req_counter += 1;
    let mut vm_consoles_map: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "console.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (_c_ref, c_val) in map {
            let vm_ref = parse_str(c_val.get("VM"), "");
            let protocol = parse_str(c_val.get("protocol"), "rfb");
            let location = parse_str(c_val.get("location"), "");
            if !vm_ref.is_empty()
                && (protocol == "rfb" || !vm_consoles_map.contains_key(&vm_ref)) {
                    vm_consoles_map.insert(vm_ref, (protocol, location));
                }
        }
    }

    // VM start times (uptime)
    *req_counter += 1;
    let mut vm_start_times: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "VM_metrics.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (m_ref, m) in map {
            if let Some(t) = m.get("start_time").and_then(|v| v.as_str()).and_then(parse_xapi_datetime) {
                vm_start_times.insert(m_ref, t);
            }
        }
    }
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // 4. VMS AND SNAPSHOTS
    *req_counter += 1;
    let mut vms: Vec<crate::model::VmRecord> = Vec::new();
    let mut snapshots: Vec<crate::model::SnapshotRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "VM.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (v_ref, v_val) in map {
            let is_control = v_val.get("is_control_domain").and_then(|b| b.as_bool()).unwrap_or(false);
            if is_control {
                // Not listed as a VM: its console becomes the host's console tab.
                let resident = parse_str(v_val.get("resident_on"), "");
                if let Some(h) = hosts.iter_mut().find(|h| h.opaque_ref == resident) {
                    let location = vm_consoles_map.get(&v_ref).map(|(_, l)| l.clone()).unwrap_or_default();
                    if !location.is_empty() {
                        h.dom0_ref = v_ref.clone();
                        h.dom0_console_url = location;
                    }
                }
                continue;
            }

            let uuid = parse_str(v_val.get("uuid"), "");
            let name_label = parse_str(v_val.get("name_label"), "VM");
            let name_desc = parse_str(v_val.get("name_description"), "");

            let is_snapshot = v_val.get("is_a_snapshot").and_then(|b| b.as_bool()).unwrap_or(false);
            if is_snapshot {
                let snapshot_of = parse_str(v_val.get("snapshot_of"), "");
                let snapshot_time = parse_str(v_val.get("snapshot_time"), "");
                let has_memory = parse_str(v_val.get("power_state"), "") == "Suspended"
                    || v_val.get("snapshot_info").and_then(|i| i.get("with_memory")).and_then(|b| b.as_bool()).unwrap_or(false);
                let snap_type = if has_memory {
                    crate::model::SnapshotType::DiskAndMemory
                } else {
                    crate::model::SnapshotType::DiskOnly
                };

                snapshots.push(crate::model::SnapshotRecord {
                    opaque_ref: v_ref,
                    uuid,
                    name_label,
                    name_description: name_desc,
                    vm_ref: snapshot_of,
                    snapshot_time: if snapshot_time.is_empty() { "Recorded Snapshot".into() } else { snapshot_time },
                    snapshot_type: snap_type,
                    size_bytes: parse_u64(v_val.get("memory_dynamic_max"), 4 * 1024 * 1024 * 1024),
                    is_current: false,
                    parent_snapshot_ref: None,
                });
                continue;
            }

            let pstate_str = parse_str(v_val.get("power_state"), "Halted");
            let power_state = match pstate_str.as_str() {
                "Running" => crate::model::VmPowerState::Running,
                "Suspended" => crate::model::VmPowerState::Suspended,
                "Paused" => crate::model::VmPowerState::Paused,
                _ => crate::model::VmPowerState::Halted,
            };

            let vcpus = parse_u32(v_val.get("VCPUs_at_startup"), 2);
            let mem_dyn_min = parse_u64(v_val.get("memory_dynamic_min"), 2 * 1024 * 1024 * 1024);
            let mem_dyn_max = parse_u64(v_val.get("memory_dynamic_max"), 4 * 1024 * 1024 * 1024);
            let mem_stat_max = parse_u64(v_val.get("memory_static_max"), 8 * 1024 * 1024 * 1024);
            let mem_actual = parse_u64(v_val.get("memory_target"), mem_dyn_max);

            let host_ref = parse_str(v_val.get("resident_on"), "");
            let is_template = v_val.get("is_a_template").and_then(|b| b.as_bool()).unwrap_or(false);
            let is_default_template = is_template
                && (v_val.get("is_default_template").and_then(|b| b.as_bool()).unwrap_or(false)
                    || v_val.get("other_config").and_then(|o| o.get("default_template")).and_then(|d| d.as_str()) == Some("true"));

            let guest_metrics_ref = parse_str(v_val.get("guest_metrics"), "");
            if let Some(n) = guest_nics.remove(&guest_metrics_ref) {
                vm_nics.insert(v_ref.clone(), n);
            }
            let (real_ip, real_os, real_ips, agent_ver) = vm_guest_metrics_map.get(&guest_metrics_ref).cloned().unwrap_or_default();
            let mut detected_os = real_os;

            // If guest metrics didn't provide OS name (e.g. guest tools not installed/running yet),
            // inspect template, platform viridian flag, and name label matching XenCenter's VM::GetOSName / IsWindows
            if detected_os.is_empty() {
                if let Some(other_cfg) = v_val.get("other_config").and_then(|o| o.as_object()) {
                    if let Some(tpl) = other_cfg.get("default_template").and_then(|t| t.as_str()) {
                        if !tpl.is_empty() {
                            detected_os = tpl.to_string();
                        }
                    } else if let Some(tpl) = other_cfg.get("base_template_name").and_then(|t| t.as_str()) {
                        if !tpl.is_empty() {
                            detected_os = tpl.to_string();
                        }
                    }
                }
            }

            if detected_os.is_empty() {
                let is_viridian = if let Some(plat) = v_val.get("platform").and_then(|p| p.as_object()) {
                    plat.get("viridian")
                        .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true")))
                        .unwrap_or(false)
                } else {
                    false
                };

                // No guessing from the VM name: only real hints are used.
                detected_os = if is_viridian {
                    "Microsoft Windows (guest tools not reporting)".to_string()
                } else {
                    "Unknown (guest tools not reporting)".to_string()
                };
            
            }

            let os_name = detected_os;

            let host_base = base_url.trim_end_matches("/jsonrpc");
            let default_console_url = format!("{}/console?uuid={}", host_base, uuid);
            let (console_protocol, console_url) = vm_consoles_map.get(&v_ref).cloned().unwrap_or_else(|| {
                ("rfb".to_string(), default_console_url.clone())
            });
            let console_url = if console_url.is_empty() {
                default_console_url
            } else {
                console_url
            };

            vms.push(crate::model::VmRecord {
                opaque_ref: v_ref,
                uuid,
                name_label,
                name_description: name_desc,
                tags: parse_tags(v_val.get("tags")),
                power_state,
                vcpus,
                memory_actual_bytes: mem_actual,
                memory_dynamic_min: mem_dyn_min,
                memory_dynamic_max: mem_dyn_max,
                memory_static_max: mem_stat_max,
                os_name,
                ip_address: real_ip,
                ip_addresses: real_ips,
                agent_distro: String::new(),
                vendor_device: v_val.get("has_vendor_device").and_then(|v| v.as_bool()).unwrap_or(false),
                agent: match (power_state == crate::model::VmPowerState::Running, agent_ver.is_empty()) {
                    (false, _) => crate::model::GuestAgent::Unknown,
                    (true, true) => crate::model::GuestAgent::Missing,
                    (true, false) => crate::model::GuestAgent::Running(agent_ver),
                },
                host_ref,
                // Filled in below from the VM's disks (VBD -> VDI virtual size)
                disk_size_bytes: 0,
                // Per-VM CPU load needs the RRD statistics: not reported here
                cpu_usage_pct: 0.0,
                uptime_seconds: if power_state == crate::model::VmPowerState::Running {
                    vm_start_times
                        .get(&parse_str(v_val.get("metrics"), ""))
                        .map(|t| (now_unix - t).max(0) as u64)
                        .unwrap_or(0)
                } else {
                    0
                },
                is_template,
                is_default_template,
                console_url,
                console_protocol,
                ha_restart_priority: parse_str(v_val.get("ha_restart_priority"), ""),
                ha_order: parse_i64(v_val.get("order")),
                ha_start_delay: parse_i64(v_val.get("start_delay")),
            });
        }
    }

    // 5. STORAGE REPOSITORIES (SR)
    *req_counter += 1;
    let mut srs: Vec<crate::model::SrRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "SR.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (s_ref, s_val) in map {
            let uuid = parse_str(s_val.get("uuid"), "");
            let name_label = parse_str(s_val.get("name_label"), "Storage");
            let name_desc = parse_str(s_val.get("name_description"), "");
            let sr_type = parse_str(s_val.get("type"), "lvm");
            let phys_size = parse_u64(s_val.get("physical_size"), 0);
            let phys_util = parse_u64(s_val.get("physical_utilisation"), 0);
            let shared = s_val.get("shared").and_then(|b| b.as_bool()).unwrap_or(true);
            let location = parse_str(s_val.get("location"), "/var/run/sr");

            srs.push(crate::model::SrRecord {
                opaque_ref: s_ref,
                uuid,
                name_label,
                name_description: name_desc,
                tags: parse_tags(s_val.get("tags")),
                sr_type,
                physical_size_bytes: phys_size,
                physical_utilisation_bytes: phys_util,
                shared,
                location,
            });
        }
    }

    // 6. NETWORKS
    *req_counter += 1;
    let mut networks: Vec<crate::model::NetworkRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "network.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (n_ref, n_val) in map {
            let uuid = parse_str(n_val.get("uuid"), "");
            let name_label = parse_str(n_val.get("name_label"), "Network");
            let name_desc = parse_str(n_val.get("name_description"), "");
            let bridge = parse_str(n_val.get("bridge"), "xenbr0");
            let mtu = parse_u32(n_val.get("MTU"), 1500);

            networks.push(crate::model::NetworkRecord {
                opaque_ref: n_ref,
                uuid,
                name_label,
                name_description: name_desc,
                tags: parse_tags(n_val.get("tags")),
                bridge,
                mtu,
            });
        }
    }

    // 7. PHYSICAL NETWORK INTERFACES (PIF)
    // Link state, speed and duplex are in PIF_metrics, not in the PIF record.
    *req_counter += 1;
    let mut pif_metrics: std::collections::HashMap<String, (bool, u32, bool)> = std::collections::HashMap::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "PIF_metrics.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (m_ref, m) in map {
            let carrier = m.get("carrier").and_then(|b| b.as_bool()).unwrap_or(false);
            // 0 / 65535 (SPEED_UNKNOWN) / garbage = unknown
            let speed = parse_u32(m.get("speed"), 0);
            let speed = if (1..65535).contains(&speed) { speed } else { 0 };
            let duplex = m.get("duplex").and_then(|b| b.as_bool()).unwrap_or(false);
            pif_metrics.insert(m_ref, (carrier, speed, duplex));
        }
    }
    *req_counter += 1;
    let mut pifs: Vec<crate::model::PifRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "PIF.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (p_ref, p_val) in map {
            let uuid = parse_str(p_val.get("uuid"), "");
            let device = parse_str(p_val.get("device"), "eth0");
            let mac = parse_str(p_val.get("MAC"), "");
            let ip = parse_str(p_val.get("IP"), "");
            let netmask = parse_str(p_val.get("netmask"), "");
            let gateway = parse_str(p_val.get("gateway"), "");
            let dns = parse_str(p_val.get("DNS"), "");
            // VLAN / bond PIFs have no metrics of their own: unknown (link shown as down)
            let (carrier, speed_mbps, duplex) = pif_metrics.get(&parse_str(p_val.get("metrics"), "")).copied().unwrap_or((false, 0, false));
            let mtu = parse_u32(p_val.get("MTU"), 1500);
            let vlan = p_val.get("VLAN").and_then(|v| v.as_i64()).unwrap_or(-1) as i32;
            let management = p_val.get("management").and_then(|b| b.as_bool()).unwrap_or(false);
            let host_ref = parse_str(p_val.get("host"), "");
            let network_ref = parse_str(p_val.get("network"), "");

            pifs.push(crate::model::PifRecord {
                opaque_ref: p_ref,
                uuid,
                device,
                mac,
                ip,
                netmask,
                gateway,
                dns,
                carrier,
                speed_mbps,
                duplex,
                mtu,
                vlan,
                management,
                host_ref,
                network_ref,
            });
        }
    }

    // 8. VIRTUAL NETWORK INTERFACES (VIF)
    *req_counter += 1;
    let mut vifs: Vec<crate::model::VifRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "VIF.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (v_ref, v_val) in map {
            let uuid = parse_str(v_val.get("uuid"), "");
            let device = parse_str(v_val.get("device"), "0");
            let mac = parse_str(v_val.get("MAC"), "");
            let mtu = parse_u32(v_val.get("MTU"), 1500);
            let currently_attached = v_val.get("currently_attached").and_then(|b| b.as_bool()).unwrap_or(true);
            let qos_rate = parse_str(v_val.get("qos_algorithm_type"), "Unlimited");
            let vm_ref = parse_str(v_val.get("VM"), "");
            let network_ref = parse_str(v_val.get("network"), "");

            // Addresses the guest reports on this network card
            let ip_address = vm_nics
                .get(&vm_ref)
                .map(|n| n.iter().filter(|(d, _)| *d == device).map(|(_, a)| a.as_str()).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();

            vifs.push(crate::model::VifRecord {
                opaque_ref: v_ref,
                uuid,
                device,
                mac,
                mtu,
                currently_attached,
                ip_address,
                qos_rate,
                vm_ref,
                network_ref,
                vlan: 0,
            });
        }
    }

    // 9. TASKS
    *req_counter += 1;
    let mut tasks: Vec<crate::model::TaskRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "task.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (t_ref, t_val) in map {
            let name_label = parse_str(t_val.get("name_label"), "Task");
            let name_desc = parse_str(t_val.get("name_description"), "");
            let status_str = parse_str(t_val.get("status"), "pending").to_lowercase();
            let status = match status_str.as_str() {
                "success" => crate::model::TaskStatus::Success,
                "failure" => crate::model::TaskStatus::Failure,
                "cancelled" | "cancelling" => crate::model::TaskStatus::Cancelled,
                _ => crate::model::TaskStatus::Pending,
            };
            let progress = parse_f32(t_val.get("progress"), 0.0);
            let created = parse_str(t_val.get("created"), "");
            let eta = parse_u32(t_val.get("eta"), 0);

            tasks.push(crate::model::TaskRecord {
                opaque_ref: t_ref,
                name_label,
                name_description: name_desc,
                status,
                progress,
                created,
                eta_seconds: eta,
            });
        }
    }

    // 10. PHYSICAL BLOCK DEVICES (PBD - SR attached to Host)
    *req_counter += 1;
    let mut pbds: Vec<crate::model::PbdRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "PBD.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (p_ref, p_val) in map {
            let uuid = parse_str(p_val.get("uuid"), "");
            let host_ref = parse_str(p_val.get("host"), "");
            let sr_ref = parse_str(p_val.get("SR"), "");
            let currently_attached = p_val.get("currently_attached").and_then(|b| b.as_bool()).unwrap_or(true);
            let mut device_config = std::collections::HashMap::new();
            if let Some(cfg_map) = p_val.get("device_config").and_then(|c| c.as_object()) {
                for (k, v) in cfg_map {
                    device_config.insert(k.clone(), parse_str(Some(v), ""));
                }
            }

            pbds.push(crate::model::PbdRecord {
                opaque_ref: p_ref,
                uuid,
                host_ref,
                sr_ref,
                device_config,
                currently_attached,
            });
        }
    }

    // 11. VIRTUAL BLOCK DEVICES (VBD - Disks attached to VMs)
    *req_counter += 1;
    let mut vbds: Vec<crate::model::VbdRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "VBD.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (v_ref, v_val) in map {
            let uuid = parse_str(v_val.get("uuid"), "");
            let vm_ref = parse_str(v_val.get("VM"), "");
            let vdi_ref = parse_str(v_val.get("VDI"), "");
            let userdevice = parse_str(v_val.get("userdevice"), "0");
            let device = parse_str(v_val.get("device"), "");
            let bootable = v_val.get("bootable").and_then(|b| b.as_bool()).unwrap_or(false);
            let mode = parse_str(v_val.get("mode"), "RW");
            let vbd_type = parse_str(v_val.get("type"), "Disk");
            let currently_attached = v_val.get("currently_attached").and_then(|b| b.as_bool()).unwrap_or(true);
            let empty = v_val.get("empty").and_then(|b| b.as_bool()).unwrap_or(false);
            let qos_rate = parse_str(v_val.get("qos_algorithm_type"), "Unlimited");

            vbds.push(crate::model::VbdRecord {
                opaque_ref: v_ref,
                uuid,
                vm_ref,
                vdi_ref,
                userdevice: userdevice.clone(),
                device: if device.is_empty() { format!("xvd{}", (b'a' + userdevice.parse::<u8>().unwrap_or(0)) as char) } else { device },
                bootable,
                mode,
                vbd_type,
                currently_attached,
                empty,
                qos_rate,
            });
        }
    }

    // 12. VIRTUAL DISK IMAGES (VDI)
    *req_counter += 1;
    let mut vdis: Vec<crate::model::VdiRecord> = Vec::new();
    if let Ok(serde_json::Value::Object(map)) = execute_call(base_url, "VDI.get_all_records", vec![sess_val.clone()], *req_counter) {
        for (v_ref, v_val) in map {
            let uuid = parse_str(v_val.get("uuid"), "");
            let name_label = parse_str(v_val.get("name_label"), "Virtual Disk");
            let name_desc = parse_str(v_val.get("name_description"), "");
            let sr_ref = parse_str(v_val.get("SR"), "");
            let virtual_size_bytes = parse_u64(v_val.get("virtual_size"), 0);
            let physical_utilisation_bytes = parse_u64(v_val.get("physical_utilisation"), 0);
            let vdi_type = parse_str(v_val.get("type"), "user");
            let read_only = v_val.get("read_only").and_then(|b| b.as_bool()).unwrap_or(false);
            let sharable = v_val.get("sharable").and_then(|b| b.as_bool()).unwrap_or(false);
            let is_a_snapshot = v_val.get("is_a_snapshot").and_then(|b| b.as_bool()).unwrap_or(false);
            let location = parse_str(v_val.get("location"), "");

            vdis.push(crate::model::VdiRecord {
                opaque_ref: v_ref,
                uuid,
                name_label,
                name_description: name_desc,
                sr_ref,
                virtual_size_bytes,
                physical_utilisation_bytes,
                vdi_type,
                read_only,
                sharable,
                is_a_snapshot,
                location,
            });
        }
    }

    // Real disk size of each VM: virtual size of its disk VDIs.
    for vm in vms.iter_mut() {
        vm.disk_size_bytes = vbds
            .iter()
            .filter(|b| b.vm_ref == vm.opaque_ref && b.vbd_type == "Disk")
            .filter_map(|b| vdis.iter().find(|d| d.opaque_ref == b.vdi_ref))
            .map(|d| d.virtual_size_bytes)
            .sum();
    }

    sync_pool_tls_trust(base_url, &sess_val, req_counter, &hosts);

    let _ = event_tx.send(XenEvent::RecordsUpdated {
        pool: pool_opt,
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
        snapshots,
    });
    Ok(())
}

/// XAPI datetime ("20261118T10:15:30Z", also with dashes / fraction) to Unix seconds.
pub(crate) fn parse_xapi_datetime(s: &str) -> Option<i64> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).take(14).collect();
    if digits.len() < 14 {
        return None;
    }
    let n = |a: usize, b: usize| digits[a..b].parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?, n(12, 14)?);
    if y < 1971 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None; // XAPI uses 19700101T00:00:00Z for "never"
    }
    // Days from civil date (Howard Hinnant's algorithm)
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se)
}

/// XenAPI int fields arrive as JSON numbers or (in some versions) strings.
fn parse_i64(val: Option<&serde_json::Value>) -> i64 {
    match val {
        Some(serde_json::Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn parse_u64(val: Option<&serde_json::Value>, default: u64) -> u64 {
    match val {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(default),
        Some(serde_json::Value::String(s)) => s.parse::<u64>().unwrap_or(default),
        _ => default,
    }
}

fn parse_u32(val: Option<&serde_json::Value>, default: u32) -> u32 {
    match val {
        Some(serde_json::Value::Number(n)) => n.as_u64().map(|v| v as u32).unwrap_or(default),
        Some(serde_json::Value::String(s)) => s.parse::<u32>().unwrap_or(default),
        _ => default,
    }
}

fn parse_f32(val: Option<&serde_json::Value>, default: f32) -> f32 {
    match val {
        Some(serde_json::Value::Number(n)) => n.as_f64().map(|v| v as f32).unwrap_or(default),
        Some(serde_json::Value::String(s)) => s.parse::<f32>().unwrap_or(default),
        _ => default,
    }
}

fn s(v: &str) -> serde_json::Value {
    serde_json::Value::String(v.to_string())
}

/// Point every disk of a built-in template's `other_config:disks` at `sr_uuid`
/// (an empty `sr=""` means the pool default SR).
pub(crate) fn disks_on_sr(disks_xml: &str, sr_uuid: &str) -> String {
    let mut out = String::with_capacity(disks_xml.len());
    let mut rest = disks_xml;
    while let Some(i) = rest.find("sr=\"") {
        out.push_str(&rest[..i]);
        out.push_str("sr=\"");
        out.push_str(sr_uuid);
        rest = &rest[i + 4..];
        match rest.find('"') {
            Some(j) => rest = &rest[j..],
            None => rest = "",
        }
    }
    out.push_str(rest);
    out
}

/// VM.clone / VM.copy of a template, then provision, settings, first
/// interface, DVD drive and start. Ok: summary; Err: what failed.
fn vm_from_template(url: &str, sess: &str, spec: &NewVmSpec, rq: &mut u64) -> Result<String, String> {
    let call = |rq: &mut u64, m: &str, p: Vec<serde_json::Value>| -> Result<serde_json::Value, String> {
        *rq += 1;
        let mut params = vec![s(sess)];
        params.extend(p);
        execute_call_smart(url, m, params, *rq)
    };
    let name = spec.name.trim();
    let copy = spec.full_copy && !spec.sr_ref.is_empty() && !spec.is_default_template;
    let vm = if copy {
        call(rq, "VM.copy", vec![s(&spec.template_ref), s(name), s(&spec.sr_ref)])
    } else {
        call(rq, "VM.clone", vec![s(&spec.template_ref), s(name)])
    }
    .map_err(|e| format!("VM '{}' not created: {}", name, e))?
    .as_str()
    .unwrap_or("")
    .to_string();
    if !vm.starts_with("OpaqueRef:") || vm == "OpaqueRef:NULL" {
        return Err(format!("VM '{}' not created: no reference returned", name));
    }
    let mut warnings: Vec<String> = Vec::new();
    let fail = |what: &str, e: String| format!("VM '{}' created but {}: {}", name, what, e);

    if spec.is_default_template && !spec.sr_uuid.is_empty() {
        if let Ok(oc) = call(rq, "VM.get_other_config", vec![s(&vm)]) {
            if let Some(d) = oc.get("disks").and_then(|d| d.as_str()) {
                let _ = call(rq, "VM.remove_from_other_config", vec![s(&vm), s("disks")]);
                call(rq, "VM.add_to_other_config", vec![s(&vm), s("disks"), s(&disks_on_sr(d, &spec.sr_uuid))])
                    .map_err(|e| fail("its disk location was not set", e))?;
            }
        }
    }
    call(rq, "VM.provision", vec![s(&vm)]).map_err(|e| fail("its disks were not created (VM.provision)", e))?;
    call(rq, "VM.set_is_a_template", vec![s(&vm), serde_json::Value::Bool(false)]).map_err(|e| fail("it is still a template", e))?;
    let _ = call(rq, "VM.set_name_description", vec![s(&vm), s(&spec.description)]);

    if let Some(n) = spec.vcpus.filter(|n| *n > 0) {
        let cur = call(rq, "VM.get_VCPUs_max", vec![s(&vm)]).ok().and_then(|v| v.as_str().and_then(|x| x.parse::<u32>().ok()).or(v.as_u64().map(|x| x as u32))).unwrap_or(0);
        let r = if n >= cur {
            call(rq, "VM.set_VCPUs_max", vec![s(&vm), s(&n.to_string())]).and_then(|_| call(rq, "VM.set_VCPUs_at_startup", vec![s(&vm), s(&n.to_string())]))
        } else {
            call(rq, "VM.set_VCPUs_at_startup", vec![s(&vm), s(&n.to_string())]).and_then(|_| call(rq, "VM.set_VCPUs_max", vec![s(&vm), s(&n.to_string())]))
        };
        if let Err(e) = r { warnings.push(format!("vCPUs not set: {}", e)); }
    }
    if let Some(m) = spec.memory_bytes.filter(|m| *m > 0) {
        let smin = call(rq, "VM.get_memory_static_min", vec![s(&vm)]).ok()
            .and_then(|v| v.as_str().and_then(|x| x.parse::<u64>().ok()).or(v.as_u64()))
            .unwrap_or(m).min(m);
        let ms = m.to_string();
        if let Err(e) = call(rq, "VM.set_memory_limits", vec![s(&vm), s(&smin.to_string()), s(&ms), s(&ms), s(&ms)]) {
            warnings.push(format!("memory not set: {}", e));
        }
    }
    if !spec.affinity.is_empty() {
        let _ = call(rq, "VM.set_affinity", vec![s(&vm), s(&spec.affinity)]);
    }
    if !spec.network_ref.is_empty() {
        let vifs = call(rq, "VM.get_VIFs", vec![s(&vm)]).ok().and_then(|v| v.as_array().map(|a| a.len())).unwrap_or(0);
        if vifs == 0 {
            let rec = serde_json::json!({
                "VM": vm, "network": spec.network_ref, "device": "0", "MAC": "", "MTU": "1500",
                "qos_algorithm_type": "", "qos_algorithm_params": {}, "other_config": {}
            });
            if let Err(e) = call(rq, "VIF.create", vec![rec]) { warnings.push(format!("network interface not added: {}", e)); }
        }
    }
    if spec.is_default_template {
        // Built-in templates have no DVD drive: add an empty one for the install ISO.
        let used: Vec<String> = call(rq, "VM.get_allowed_VBD_devices", vec![s(&vm)]).ok()
            .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(String::from)).collect()))
            .unwrap_or_default();
        let dev = if used.iter().any(|d| d == "3") { "3".to_string() } else { used.first().cloned().unwrap_or_else(|| "3".into()) };
        let rec = serde_json::json!({
            "VM": vm, "VDI": "OpaqueRef:NULL", "userdevice": dev, "bootable": true, "mode": "RO",
            "type": "CD", "unpluggable": true, "empty": true, "other_config": {},
            "qos_algorithm_type": "", "qos_algorithm_params": {}
        });
        if let Err(e) = call(rq, "VBD.create", vec![rec]) { warnings.push(format!("DVD drive not added: {}", e)); }
    }
    if spec.start {
        let r = if spec.affinity.is_empty() {
            call(rq, "VM.start", vec![s(&vm), serde_json::Value::Bool(false), serde_json::Value::Bool(false)])
        } else {
            call(rq, "VM.start_on", vec![s(&vm), s(&spec.affinity), serde_json::Value::Bool(false), serde_json::Value::Bool(false)])
        };
        if let Err(e) = r { warnings.push(format!("not started: {}", e)); }
    }
    if warnings.is_empty() {
        Ok(format!("VM '{}' created{}", name, if spec.start { " and started" } else { "" }))
    } else {
        Err(format!("VM '{}' created, but {}", name, warnings.join("; ")))
    }
}

/// Destroy a custom template and the disks only it uses. Built-in templates are refused.
fn template_destroy(url: &str, sess: &str, tpl: &str, rq: &mut u64) -> Result<String, String> {
    let call = |rq: &mut u64, m: &str, p: Vec<serde_json::Value>| -> Result<serde_json::Value, String> {
        *rq += 1;
        let mut params = vec![s(sess)];
        params.extend(p);
        execute_call_smart(url, m, params, *rq)
    };
    let rec = call(rq, "VM.get_record", vec![s(tpl)]).map_err(|e| format!("Template not deleted: {}", e))?;
    if rec.get("is_a_template").and_then(|b| b.as_bool()) != Some(true) {
        return Err("Not deleted: it is not a template".into());
    }
    if rec.get("is_default_template").and_then(|b| b.as_bool()) == Some(true)
        || rec.get("other_config").and_then(|o| o.get("default_template")).and_then(|d| d.as_str()) == Some("true")
    {
        return Err("Built-in templates are not deleted".into());
    }
    let name = rec.get("name_label").and_then(|n| n.as_str()).unwrap_or("template").to_string();
    let mut vdis = Vec::new();
    for vbd in rec.get("VBDs").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let Some(vbd) = vbd.as_str() else { continue };
        let Ok(r) = call(rq, "VBD.get_record", vec![s(vbd)]) else { continue };
        if r.get("type").and_then(|t| t.as_str()) != Some("Disk") { continue; }
        if let Some(vdi) = r.get("VDI").and_then(|v| v.as_str()).filter(|v| *v != "OpaqueRef:NULL") {
            // Keep a disk another VM also uses.
            let users = call(rq, "VDI.get_VBDs", vec![s(vdi)]).ok().and_then(|v| v.as_array().map(|a| a.len())).unwrap_or(2);
            if users <= 1 { vdis.push(vdi.to_string()); }
        }
    }
    call(rq, "VM.destroy", vec![s(tpl)]).map_err(|e| format!("Template '{}' not deleted: {}", name, e))?;
    let mut failed = 0;
    for vdi in &vdis {
        if call(rq, "VDI.destroy", vec![s(vdi)]).is_err() { failed += 1; }
    }
    if failed == 0 {
        Ok(format!("Template '{}' deleted with {} disk(s)", name, vdis.len()))
    } else {
        Err(format!("Template '{}' deleted; {} of its disks could not be removed", name, failed))
    }
}

fn parse_str(val: Option<&serde_json::Value>, default: &str) -> String {
    match val {
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => default.to_string(),
    }
}

/// XAPI `tags` field: an array of strings.
fn parse_tags(val: Option<&serde_json::Value>) -> Vec<String> {
    val.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(String::from).filter(|t| !t.is_empty()).collect())
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub enum XenCallError {
    HostIsSlave(String),
    SessionInvalid,
    AuthFailed(String),
    Failure(Vec<String>),
    Other(String),
}

impl std::fmt::Display for XenCallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            XenCallError::HostIsSlave(ip) => write!(f, "Host is a pool slave (Master IP: {})", ip),
            XenCallError::SessionInvalid => write!(f, "Session is invalid or expired"),
            XenCallError::AuthFailed(msg) => write!(f, "Authentication failed: {}", msg),
            XenCallError::Failure(errs) => write!(f, "{}", errs.join(": ")),
            XenCallError::Other(msg) => write!(f, "{}", msg),
        }
    }
}

#[derive(Debug)]
pub enum LoginError {
    HostIsSlave(String),
    SessionInvalid,
    HttpError(String),
    AuthFailed(String),
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoginError::HostIsSlave(ip) => write!(f, "Host is a pool slave (Master IP: {})", ip),
            LoginError::SessionInvalid => write!(f, "Session is invalid or expired"),
            LoginError::AuthFailed(msg) => write!(f, "{}", msg),
            LoginError::HttpError(msg) => write!(f, "{}", msg),
        }
    }
}

fn extract_error_strings(val: &serde_json::Value) -> Vec<String> {
    if let Some(arr) = val.as_array() {
        return arr.iter().map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        }).collect();
    }
    if let Some(s) = val.as_str() {
        return vec![s.to_string()];
    }
    if let Some(obj) = val.as_object() {
        if let Some(data) = obj.get("data") {
            let res = extract_error_strings(data);
            if !res.is_empty() {
                return res;
            }
        }
        if let Some(desc) = obj.get("ErrorDescription") {
            let res = extract_error_strings(desc);
            if !res.is_empty() {
                return res;
            }
        }
        if let Some(msg) = obj.get("message").and_then(|m| m.as_str()) {
            return vec![msg.to_string()];
        }
    }
    vec![val.to_string()]
}

fn classify_error_strings(errs: Vec<String>) -> XenCallError {
    if let Some(first) = errs.first() {
        if first == "HOST_IS_SLAVE" {
            let master_ip = errs.get(1).cloned().unwrap_or_default();
            return XenCallError::HostIsSlave(master_ip);
        } else if first == "SESSION_INVALID" {
            return XenCallError::SessionInvalid;
        } else if first == "HOST_AUTHENTICATION_FAILED" || first.contains("AUTHENTICATION_FAILED") {
            return XenCallError::AuthFailed("Invalid username or password".into());
        }
    }
    XenCallError::Failure(errs)
}

fn unpack_xenapi_json(raw: &str) -> Result<serde_json::Value, XenCallError> {
    let parsed: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| XenCallError::Other(format!("JSON parse error: {}", e)))?;

    // 1. Check for standard JSON-RPC error field: {"jsonrpc": "2.0", "error": ...}
    if let Some(err_val) = parsed.get("error") {
        if !err_val.is_null() {
            let errs = extract_error_strings(err_val);
            return Err(classify_error_strings(errs));
        }
    }

    // 2. Check for XenAPI wrapped envelope at root: {"Status": "...", "Value": ..., "ErrorDescription": ...}
    if let Some(status) = parsed.get("Status").and_then(|s| s.as_str()) {
        if status == "Success" {
            return Ok(parsed.get("Value").cloned().unwrap_or(serde_json::Value::Null));
        } else {
            let errs = parsed.get("ErrorDescription")
                .map(extract_error_strings)
                .unwrap_or_else(|| vec!["Operation failed".into()]);
            return Err(classify_error_strings(errs));
        }
    }

    // 3. Check for JSON-RPC result field: {"jsonrpc": "2.0", "result": ...}
    if let Some(res_val) = parsed.get("result") {
        // If result is itself a wrapped XenAPI envelope: {"Status": "Success", "Value": ...}
        if let Some(obj) = res_val.as_object() {
            if let Some(status) = obj.get("Status").and_then(|s| s.as_str()) {
                if status == "Success" {
                    return Ok(obj.get("Value").cloned().unwrap_or(serde_json::Value::Null));
                } else {
                    let errs = obj.get("ErrorDescription")
                        .map(extract_error_strings)
                        .unwrap_or_else(|| vec!["Operation failed".into()]);
                    return Err(classify_error_strings(errs));
                }
            }
        }
        // Result is the direct value (string, object map, array, etc.)
        return Ok(res_val.clone());
    }

    // 4. If neither "result" nor "error" nor "Status", but is an object or array, return it directly
    if parsed.is_object() || parsed.is_array() {
        return Ok(parsed);
    }

    Err(XenCallError::Other("Empty or unexpected response from XenAPI server".into()))
}

/// Open a separate XAPI session on the pool master behind `api_url`
/// (used by long cross-pool copies so they survive reconnects of the UI session).
pub(crate) fn login_dedicated(api_url: &str, user: &str, pass: &str, allow_untrusted: bool) -> Result<(String, String), String> {
    let u = crate::net::parse_url(api_url)?;
    attempt_login(&u.host, u.port, user, pass, allow_untrusted, 1).map_err(|e| e.to_string())
}

pub(crate) fn logout(api_url: &str, session: &str) {
    let _ = execute_call(api_url, "session.logout", vec![serde_json::Value::String(session.to_string())], 1);
}

/// Log in again with the saved settings, following a new pool master after a failover.
fn relogin(c: &ConnectConfig, req: u64) -> Result<(String, String), LoginError> {
    match attempt_login(&c.host, c.port, &c.username, &c.password, c.allow_untrusted_certs, req) {
        Ok(r) => Ok(r),
        Err(LoginError::HostIsSlave(master)) => {
            attempt_login(&master, c.port, &c.username, &c.password, c.allow_untrusted_certs, req + 1)
        }
        Err(e) => Err(e),
    }
}

fn attempt_login(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    allow_untrusted: bool,
    req_id: u64,
) -> Result<(String, String), LoginError> {
    // Sanitize host string
    let clean_host = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let target_host = clean_host.split(':').next().unwrap_or(clean_host);

    let payload = JsonRpcRequest {
        jsonrpc: "2.0".into(),
        method: "session.login_with_password".into(),
        params: vec![
            serde_json::Value::String(user.into()),
            serde_json::Value::String(pass.into()),
            serde_json::Value::String("1.3".into()),
            serde_json::Value::String("inXpire Hypervisor Control".into()),
        ],
        id: req_id,
    };

    // Security: credentials are only ever sent over TLS. Self-signed hosts are handled by
    // certificate pinning in `crate::net` (when "accept self-signed" is enabled) instead of
    // the former silent downgrade to plain HTTP. Plain HTTP only if port 80 is set explicitly.
    crate::net::set_allow_untrusted(clean_host_for_policy(host), allow_untrusted);
    let urls = if port == 80 {
        vec![format!("http://{}:{}/jsonrpc", target_host, port)]
    } else {
        vec![format!("https://{}:{}/jsonrpc", target_host, port)]
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| LoginError::HttpError(e.to_string()))?;
    login_on(urls, &payload_json)
}

/// Send the login to each address until one answers.
fn login_on(urls: Vec<String>, payload_json: &str) -> Result<(String, String), LoginError> {
    let mut last_err = String::new();
    for url in urls {
        {
            match crate::net::post_json(&url, payload_json, 15) {
                Ok(response) => {
                    let body = response.as_str();

                    match unpack_xenapi_json(body) {
                        Ok(val) => {
                            if let Some(sess) = val.as_str() {
                                return Ok((sess.to_string(), url));
                            } else if let Some(sess) = val.get("Value").and_then(|v| v.as_str()) {
                                return Ok((sess.to_string(), url));
                            } else {
                                last_err = format!("Unexpected login response format: {}", val);
                            }
                        }
                        Err(XenCallError::HostIsSlave(master_ip)) => {
                            return Err(LoginError::HostIsSlave(master_ip));
                        }
                        Err(XenCallError::SessionInvalid) => {
                            return Err(LoginError::SessionInvalid);
                        }
                        Err(XenCallError::AuthFailed(msg)) => {
                            return Err(LoginError::AuthFailed(msg));
                        }
                        Err(XenCallError::Failure(errs)) => {
                            // Not about the password (HOST_STILL_BOOTING...): worth trying again
                            return Err(LoginError::HttpError(errs.join(": ")));
                        }
                        Err(XenCallError::Other(e)) => {
                            last_err = e;
                        }
                    }
                }
                Err(e) => {
                    last_err = format!("Connection error on {}: {}", url, e);
                }
            }
        }
    }

    Err(LoginError::HttpError(last_err))
}

/// Run a long XenAPI operation as an `Async.*` task and wait for it.
/// `params` excludes the session id. Returns the task result string.
pub(crate) fn call_async_wait(
    url: &str,
    sess: &str,
    req: &mut u64,
    method: &str,
    params: Vec<serde_json::Value>,
    timeout_secs: u64,
) -> Result<String, String> {
    call_async_wait_cancellable(url, sess, req, method, params, timeout_secs, &|| false)
}

/// Like `call_async_wait`; when `cancel()` turns true the task is cancelled on the server.
pub(crate) fn call_async_wait_cancellable(
    url: &str,
    sess: &str,
    req: &mut u64,
    method: &str,
    params: Vec<serde_json::Value>,
    timeout_secs: u64,
    cancel: &dyn Fn() -> bool,
) -> Result<String, String> {
    call_async_wait_reporting(url, sess, req, method, params, timeout_secs, cancel, &|| {})
}

/// Like `call_async_wait_cancellable`; `accepted()` runs once the server has created the task.
#[allow(clippy::too_many_arguments)]
fn call_async_wait_reporting(
    url: &str,
    sess: &str,
    req: &mut u64,
    method: &str,
    params: Vec<serde_json::Value>,
    timeout_secs: u64,
    cancel: &dyn Fn() -> bool,
    accepted: &dyn Fn(),
) -> Result<String, String> {
    use serde_json::json;
    let mut full = vec![json!(sess)];
    full.extend(params);
    *req += 1;
    let task = execute_call(url, method, full, *req)?
        .as_str()
        .map(String::from)
        .ok_or_else(|| format!("{}: no task returned", method))?;
    accepted();
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    let mut status_errors = 0;
    let result = loop {
        if cancel() {
            *req += 1;
            let _ = execute_call(url, "task.cancel", vec![json!(sess), json!(task)], *req);
            break Err(format!("{}: cancelled by user", method));
        }
        *req += 1;
        let status = match execute_call(url, "task.get_status", vec![json!(sess), json!(task)], *req) {
            Ok(v) => {
                status_errors = 0;
                v.as_str().unwrap_or("").to_string()
            }
            Err(e) => {
                status_errors += 1;
                if status_errors >= 5 {
                    break Err(format!("{}: lost contact with the pool while waiting: {}", method, e));
                }
                String::new()
            }
        };
        match status.as_str() {
            "success" => {
                *req += 1;
                let r = execute_call(url, "task.get_result", vec![json!(sess), json!(task)], *req)
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .unwrap_or_default();
                break Ok(r);
            }
            "failure" | "cancelled" => {
                *req += 1;
                let info = execute_call(url, "task.get_error_info", vec![json!(sess), json!(task)], *req)
                    .map(|v| v.to_string())
                    .unwrap_or_else(|e| e);
                break Err(format!("{} {}: {}", method, status, info));
            }
            _ if std::time::Instant::now() > deadline => {
                break Err(format!("{} still running after {}s", method, timeout_secs));
            }
            _ => thread::sleep(Duration::from_secs(1)),
        }
    };
    *req += 1;
    let _ = execute_call(url, "task.destroy", vec![json!(sess), json!(task)], *req);
    result
}

fn clean_host_for_policy(host: &str) -> &str {
    let h = host.trim().trim_start_matches("https://").trim_start_matches("http://");
    let h = h.split('/').next().unwrap_or(h);
    match h.rsplit_once(':') {
        Some((a, p)) if p.chars().all(|c| c.is_ascii_digit()) && !a.contains(':') => a,
        _ => h,
    }
}

/// XenAPI calls that can run longer than the 25 s HTTP timeout. They are sent
/// as `Async.*` tasks and awaited, so a slow migration / shutdown / SR operation
/// is no longer reported as failed while it actually succeeds on the server.
const LONG_RUNNING: &[&str] = &[
    "VM.start", "VM.start_on", "VM.clean_shutdown", "VM.hard_shutdown", "VM.clean_reboot", "VM.hard_reboot",
    "VM.suspend", "VM.resume", "VM.pool_migrate", "VM.migrate_send", "VM.clone", "VM.copy", "VM.snapshot",
    "VM.checkpoint", "VM.revert", "VM.destroy", "VM.provision",
    "SR.create", "SR.destroy", "SR.scan", "SR.forget", "SR.introduce",
    "PBD.plug", "PBD.unplug",
    "VDI.create", "VDI.resize", "VDI.destroy", "VDI.copy",
    "VBD.plug", "VBD.unplug", "VBD.insert", "VBD.eject",
    "host.evacuate", "host.reboot", "host.shutdown", "host.disable", "host.enable",
    "pool.eject", "pool.join",
    // administration window
    "host.call_plugin", "pool.designate_new_master", "pool.create_VLAN_from_PIF", "Bond.create", "Bond.destroy",
    "VDI.pool_migrate", "VMSS.snapshot_now", "VM_appliance.start", "VM_appliance.clean_shutdown",
    "VM_appliance.hard_shutdown", "pool.enable_external_auth", "pool.disable_external_auth", "PUSB.scan",
    "PUSB.set_passthrough_enabled",
];

/// Maximum wait for a long-running task (large migrations / copies take a while).
const LONG_TASK_TIMEOUT_SECS: u64 = 4 * 3600;

pub(crate) fn is_long_running(method: &str) -> bool {
    LONG_RUNNING.contains(&method)
}

/// Turn an Async task result ("<value>OpaqueRef:…</value>" or plain text) into
/// the value the synchronous call would have returned.
pub(crate) fn async_result_value(raw: &str) -> serde_json::Value {
    if let Some(r) = transfer::extract_refs(raw).into_iter().next() {
        return serde_json::Value::String(r);
    }
    let text = raw.trim().trim_start_matches("<value>").trim_end_matches("</value>").trim();
    serde_json::Value::String(text.to_string())
}

/// `execute_call`, but long-running methods go through an Async task.
/// `params[0]` must be the session id (true for every XenAPI method call).
/// XAPI method and parameters of a VM power action.
fn power_call(action: &str, sess: &str, vm_ref: &str) -> (&'static str, Vec<serde_json::Value>) {
    let method = match action {
        "start" => "VM.start",
        "shutdown" => "VM.clean_shutdown",
        "force_shutdown" => "VM.hard_shutdown",
        "reboot" => "VM.clean_reboot",
        "force_reboot" => "VM.hard_reboot",
        "suspend" => "VM.suspend",
        "resume" => "VM.resume",
        _ => "VM.start",
    };
    let mut params = vec![serde_json::Value::String(sess.to_string()), serde_json::Value::String(vm_ref.to_string())];
    if matches!(action, "start" | "resume") {
        // start_paused = false, force = false
        params.push(serde_json::Value::Bool(false));
        params.push(serde_json::Value::Bool(false));
    }
    (method, params)
}

pub(crate) fn execute_call_smart(
    base_url: &str,
    method: &str,
    params: Vec<serde_json::Value>,
    req_id: u64,
) -> Result<serde_json::Value, String> {
    if !is_long_running(method) {
        return execute_call(base_url, method, params, req_id);
    }
    let mut it = params.into_iter();
    let sess = it.next().and_then(|v| v.as_str().map(String::from)).ok_or("missing session id")?;
    let mut req = req_id;
    call_async_wait(base_url, &sess, &mut req, &format!("Async.{}", method), it.collect(), LONG_TASK_TIMEOUT_SECS)
        .map(|r| async_result_value(&r))
}

pub(crate) fn execute_call(
    base_url: &str,
    method: &str,
    params: Vec<serde_json::Value>,
    req_id: u64,
) -> Result<serde_json::Value, String> {
    let payload = JsonRpcRequest {
        jsonrpc: "2.0".into(),
        method: method.into(),
        params,
        id: req_id,
    };

    let payload_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    let response = crate::net::post_json(base_url, &payload_json, 25)?;
    let body = response.as_str();
    match unpack_xenapi_json(body) {
        Ok(val) => Ok(val),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn built_in_template_disks_go_to_the_chosen_sr() {
        let xml = r#"<provision><disk device="0" size="10737418240" sr="" bootable="true" type="system"/><disk device="1" size="1" sr="old-uuid" bootable="false" type="system"/></provision>"#;
        let out = super::disks_on_sr(xml, "abc-123");
        assert_eq!(out.matches(r#"sr="abc-123""#).count(), 2);
        assert!(!out.contains(r#"sr="""#) && !out.contains("old-uuid"));
        assert!(out.contains(r#"size="10737418240""#) && out.ends_with("</provision>"));
    }

    use super::*;

    #[test]
    fn only_a_refused_password_counts_as_refused() {
        // Two answers from a stand-in host: starting up, then wrong password
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for err in ["HOST_STILL_BOOTING", "SESSION_AUTHENTICATION_FAILED"] {
                let (mut s, _) = l.accept().unwrap();
                let mut b = [0u8; 8192];
                let mut raw = Vec::new();
                while !raw.ends_with(b"}") {
                    let n = s.read(&mut b).unwrap();
                    raw.extend_from_slice(&b[..n]);
                }
                let body = format!(r#"{{"jsonrpc":"2.0","error":{{"code":1,"message":"{0}","data":["{0}"]}},"id":1}}"#, err);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            }
        });
        let url = format!("http://127.0.0.1:{}/jsonrpc", port);
        let mut answers = Vec::new();
        for _ in 0..2 {
            answers.push(login_on(vec![url.clone()], "{\"a\":1}"));
        }
        assert!(matches!(&answers[0], Err(LoginError::HttpError(e)) if e.contains("BOOTING")));
        assert!(matches!(&answers[1], Err(LoginError::AuthFailed(_))));
    }

    #[test]
    fn test_link_watch() {
        let mut w = LinkWatch::default();
        // two failures: still connected
        assert!(w.failed("timeout").is_none());
        assert!(w.failed("timeout").is_none());
        assert!(!w.is_lost());
        // a success in between starts the count again
        assert!(w.ok().is_none());
        assert!(w.failed("timeout").is_none());
        assert!(w.failed("timeout").is_none());
        // third failure in a row: lost, reported once
        assert!(matches!(w.failed("refused"), Some(XenEvent::ConnectionLost(r)) if r.contains("refused")));
        assert!(w.is_lost());
        assert!(w.failed("refused").is_none());
        // back: restored, reported once
        assert!(matches!(w.ok(), Some(XenEvent::ConnectionRestored)));
        assert!(w.ok().is_none());
    }

    #[test]
    fn test_parse_xapi_datetime() {
        assert_eq!(parse_xapi_datetime("20261118T10:15:30Z"), Some(1_794_996_930));
        assert_eq!(parse_xapi_datetime("2026-11-18T10:15:30.000Z"), Some(1_794_996_930));
        assert_eq!(parse_xapi_datetime("19700101T00:00:00Z"), None);
        assert_eq!(parse_xapi_datetime("bad"), None);
    }

    #[test]
    fn test_long_running_classification() {
        assert!(is_long_running("VM.pool_migrate"));
        assert!(is_long_running("VM.clean_shutdown"));
        assert!(!is_long_running("VM.set_name_label"));
        assert!(!is_long_running("session.logout"));
    }

    #[test]
    fn test_async_result_value() {
        assert_eq!(async_result_value("<value>OpaqueRef:ab-12</value>"), serde_json::json!("OpaqueRef:ab-12"));
        assert_eq!(async_result_value("<value></value>"), serde_json::json!(""));
        assert_eq!(async_result_value("42"), serde_json::json!("42"));
    }

    #[test]
    fn test_unpack_standard_jsonrpc_string_result() {
        // This is the exact response from XCP-ng / XenAPI session.login_with_password
        let raw = r#"{"jsonrpc":"2.0","result":"OpaqueRef:7eb17834-080c-4395-88e2-04dbd1810411","id":1}"#;
        let val = unpack_xenapi_json(raw).expect("Should parse standard string result");
        assert_eq!(val.as_str().unwrap(), "OpaqueRef:7eb17834-080c-4395-88e2-04dbd1810411");
    }

    #[test]
    fn test_unpack_standard_jsonrpc_object_result() {
        let raw = r#"{"jsonrpc":"2.0","result":{"OpaqueRef:vm1":{"uuid":"u-123","name_label":"test-vm"}},"id":2}"#;
        let val = unpack_xenapi_json(raw).expect("Should parse object records result");
        assert!(val.is_object());
        assert!(val.get("OpaqueRef:vm1").is_some());
    }

    #[test]
    fn test_unpack_wrapped_envelope_success() {
        let raw = r#"{"jsonrpc":"2.0","result":{"Status":"Success","Value":"OpaqueRef:abc"},"id":1}"#;
        let val = unpack_xenapi_json(raw).expect("Should parse wrapped success");
        assert_eq!(val.as_str().unwrap(), "OpaqueRef:abc");
    }

    #[test]
    fn test_unpack_wrapped_envelope_failure_host_slave() {
        let raw = r#"{"jsonrpc":"2.0","result":{"Status":"Failure","ErrorDescription":["HOST_IS_SLAVE","192.0.2.100"]},"id":1}"#;
        let err = unpack_xenapi_json(raw).expect_err("Should detect failure");
        match err {
            XenCallError::HostIsSlave(master_ip) => assert_eq!(master_ip, "192.0.2.100"),
            other => panic!("Expected HostIsSlave, got {:?}", other),
        }
    }

    #[test]
    fn test_unpack_jsonrpc_error_object() {
        let raw = r#"{"jsonrpc":"2.0","error":{"code":-32603,"message":"Internal error","data":["HOST_IS_SLAVE","192.0.2.100"]},"id":1}"#;
        let err = unpack_xenapi_json(raw).expect_err("Should detect error");
        match err {
            XenCallError::HostIsSlave(master_ip) => assert_eq!(master_ip, "192.0.2.100"),
            other => panic!("Expected HostIsSlave, got {:?}", other),
        }
    }

    #[test]
    fn test_unpack_toplevel_xenapi_success() {
        let raw = r#"{"Status":"Success","Value":"OpaqueRef:xyz"}"#;
        let val = unpack_xenapi_json(raw).expect("Should parse top-level XenAPI success");
        assert_eq!(val.as_str().unwrap(), "OpaqueRef:xyz");
    }

    #[test]
    fn test_unpack_toplevel_xenapi_auth_failure() {
        let raw = r#"{"Status":"Failure","ErrorDescription":["HOST_AUTHENTICATION_FAILED"]}"#;
        let err = unpack_xenapi_json(raw).expect_err("Should detect auth failure");
        match err {
            XenCallError::AuthFailed(_) => (),
            other => panic!("Expected AuthFailed, got {:?}", other),
        }
    }
}

/// `networks` of a VM_guest_metrics record ("0/ip", "0/ipv4/0", "1/ipv6/0", ...) as (card number,
/// address), in card order, IPv4 first. Cards with no address are reported as empty strings.
fn guest_addresses(networks: Option<&serde_json::Value>) -> Vec<(String, String)> {
    let Some(map) = networks.and_then(|n| n.as_object()) else { return Vec::new() };
    let mut found: Vec<(u32, bool, &String, String)> = map
        .iter()
        .filter_map(|(k, v)| {
            let (card, kind) = k.split_once('/')?;
            let addr = v.as_str()?.split('/').next()?.trim().to_string();
            let known = kind == "ip" || kind.starts_with("ipv4") || kind.starts_with("ipv6");
            (known && crate::pve::map::usable_ip(&addr) && addr != "0.0.0.0").then(|| (card.parse().unwrap_or(u32::MAX), addr.contains(':'), k, addr))
        })
        .collect();
    found.sort();
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, _, k, addr) in found {
        let card = k.split('/').next().unwrap_or("").to_string();
        if !out.iter().any(|(c, a)| *c == card && *a == addr) {
            out.push((card, addr));
        }
    }
    out
}

/// The address shown for the VM: the first IPv4, else the first IPv6.
fn main_address(all: &[String]) -> String {
    all.iter().find(|a| a.contains('.')).or(all.first()).cloned().unwrap_or_default()
}

/// Version of the management agent in a VM_guest_metrics record ("" = not installed): the kernel
/// drivers alone leave `PV_drivers_version` empty.
fn agent_version(gm: &serde_json::Value) -> String {
    let v = |k: &str| gm.get("PV_drivers_version").map(|m| parse_str(m.get(k), "")).unwrap_or_default();
    let parts: Vec<String> = ["major", "minor", "micro"].iter().map(|k| v(k)).filter(|s| !s.is_empty()).collect();
    match v("build") {
        b if !parts.is_empty() && !b.is_empty() => format!("{}-{}", parts.join("."), b),
        _ => parts.join("."),
    }
}

#[cfg(test)]
mod agent_tests {
    #[test]
    fn agent_version_from_guest_metrics() {
        let gm = |v: serde_json::Value| super::agent_version(&serde_json::json!({ "PV_drivers_version": v, "PV_drivers_detected": true }));
        assert_eq!(gm(serde_json::json!({"major": "8", "minor": "4", "micro": "0", "build": "1"})), "8.4.0-1");
        assert_eq!(gm(serde_json::json!({"major": "7", "minor": "20", "micro": "0"})), "7.20.0");
        assert_eq!(gm(serde_json::json!({})), "", "drivers without the agent");
    }

    #[test]
    fn addresses_from_any_card() {
        let read = |v: serde_json::Value| super::guest_addresses(Some(&v));
        let pair = |c: &str, a: &str| (c.to_string(), a.to_string());
        // first card without address: the second one counts
        let v = read(serde_json::json!({"0/ip": "", "0/ipv4/0": "", "0/ipv6/0": "fe80::1", "1/ip": "192.0.2.7", "1/ipv4/0": "192.0.2.7"}));
        assert_eq!(v, vec![pair("1", "192.0.2.7")]);
        // no DHCP answer on the first card
        assert_eq!(read(serde_json::json!({"0/ip": "169.254.3.4", "10/ip": "192.0.2.10", "2/ip": "192.0.2.2"})), vec![pair("2", "192.0.2.2"), pair("10", "192.0.2.10")]);
        // IPv6 only, and IPv4 preferred
        let all = |v: serde_json::Value| read(v).into_iter().map(|(_, a)| a).collect::<Vec<_>>();
        assert_eq!(super::main_address(&all(serde_json::json!({"0/ipv6/0": "2001:db8::5"}))), "2001:db8::5");
        assert_eq!(super::main_address(&all(serde_json::json!({"0/ipv6/0": "2001:db8::5", "1/ip": "192.0.2.9"}))), "192.0.2.9");
        assert!(read(serde_json::json!({})).is_empty());
    }
}
