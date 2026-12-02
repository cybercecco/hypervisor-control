//! Xen Orchestra integration: backup status per VM, restore points, VM restore
//! and file-level restore.
//!
//! XO speaks JSON-RPC 2.0 over a WebSocket at `wss://<xo>/api/` (the same API
//! its web UI uses). The TLS layer is ours (`net::connect_url`): same CA /
//! pinning policy and first-connection confirmation as the XCP-ng pools.
//!
//! Methods used (xo-server `api/session.mjs`, `api/backup-ng.mjs`):
//! `session.signIn`, `backupNg.getAllJobs`, `schedule.getAll`, `remote.getAll`,
//! `backupNg.getLogs`, `backupNg.listVmBackups`, `backupNg.importVmBackup`,
//! `backupNg.runJob`, `backupNg.listPartitions`, `backupNg.listFiles`,
//! `backupNg.fetchFiles`.

#![allow(dead_code)]

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

/// Parameters of `backupNg.importVmBackup` (as sent by xo-web `restoreBackup`).
fn restore_params(backup_id: &str, sr_uuid: &str, new_macs: bool) -> Value {
    json!({ "id": backup_id, "sr": sr_uuid, "settings": { "newMacAddresses": new_macs } })
}

/// Connection settings of the XO server (password kept in memory only here).
#[derive(Clone)]
pub struct XoConnect {
    /// "host" or "host:port"
    pub address: String,
    pub username: String,
    pub password: String,
    /// One-time 2FA code, used for this login only (never stored)
    pub otp: Option<String>,
    /// XO authentication token: replaces username/password and bypasses 2FA
    pub token: Option<String>,
    pub allow_untrusted: bool,
}

impl std::fmt::Debug for XoConnect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "XoConnect({} as {}, ***)", self.address, self.username)
    }
}

impl XoConnect {
    pub fn ws_url(&self) -> String {
        format!("wss://{}/api/", self.address.trim().trim_end_matches('/'))
    }
    pub fn https_base(&self) -> String {
        format!("https://{}", self.address.trim().trim_end_matches('/'))
    }
    pub fn host(&self) -> String {
        crate::net::parse_url(&self.https_base()).map(|u| u.host).unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum BackupState {
    Success,
    Failure,
    Running,
    Interrupted,
    Skipped,
}

impl BackupState {
    pub fn parse(s: &str) -> Self {
        match s {
            "success" => Self::Success,
            "failure" => Self::Failure,
            "pending" => Self::Running,
            "interrupted" => Self::Interrupted,
            _ => Self::Skipped,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Success => "OK",
            Self::Failure => "Failed",
            Self::Running => "Running",
            Self::Interrupted => "Interrupted",
            Self::Skipped => "Skipped",
        }
    }
}

/// Outcome of one VM inside one backup job run.
#[derive(Debug, Clone)]
pub struct VmRun {
    pub vm_uuid: String,
    pub job_id: String,
    pub job_name: String,
    pub state: BackupState,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct BackupDisk {
    pub id: String,
    pub name: String,
}

/// One restore point (`XoVmBackupArchive`).
#[derive(Debug, Clone)]
pub struct RestorePoint {
    pub id: String,
    pub remote_id: String,
    pub vm_uuid: String,
    pub vm_name: String,
    pub job_id: String,
    pub mode: String,
    pub size: u64,
    pub timestamp_ms: i64,
    pub with_memory: bool,
    pub disks: Vec<BackupDisk>,
}

#[derive(Debug, Clone)]
pub struct Remote {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub mode: String,
    pub schedule_ids: Vec<String>,
    /// Fixed VM list (uuids); None = smart mode (tag / pool pattern)
    pub vms: Option<Vec<String>>,
    pub remotes: Vec<String>,
    /// Disaster / continuous replication job (copies to SRs)
    pub has_srs: bool,
    pub compression: String,
    pub schedules: Vec<Schedule>,
    /// Job settings as stored by XO ("" = global, schedule id = per schedule)
    pub settings: Value,
    /// Raw patterns as stored by XO (kept unchanged when the app cannot rebuild them)
    pub vms_raw: Value,
    pub srs_raw: Value,
}

impl Job {
    /// The app edits rolling backup / delta backup jobs to remotes with a fixed VM list.
    pub fn editable(&self) -> bool {
        self.edit_block_reason().is_none()
    }

    /// Why the app cannot edit this job (None = it can).
    pub fn edit_block_reason(&self) -> Option<&'static str> {
        if !matches!(self.mode.as_str(), "full" | "delta") {
            Some("unknown job mode: edit it in the Xen Orchestra web UI")
        } else if self.remotes.is_empty() && !self.has_srs {
            Some("the job has neither remotes nor SRs: edit it in the Xen Orchestra web UI")
        } else {
            None
        }
    }
    pub fn setting(&self, key: &str, name: &str) -> Option<&Value> {
        self.settings.get(key).and_then(|k| k.get(name))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    pub cron: String,
    pub enabled: bool,
    pub timezone: String,
}

/// A schedule of a job being created or edited.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScheduleSpec {
    /// None = new schedule
    pub id: Option<String>,
    pub name: String,
    pub cron: String,
    pub enabled: bool,
    pub timezone: String,
    /// Backups kept on the remote(s) (`exportRetention`)
    pub export_retention: u32,
    /// Rolling snapshots kept on the VM's SR (`snapshotRetention`, 0 = none)
    pub snapshot_retention: u32,
    /// Delta: force a full backup every N runs (`fullInterval`, 0 = XO default)
    pub full_interval: u32,
}

/// A backup job to create or edit (`backupNg.createJob` / `editJob`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobSpec {
    pub id: Option<String>,
    pub name: String,
    /// "full" (rolling backup) or "delta"
    pub mode: String,
    /// "" / "native" / "zstd" (full mode only)
    pub compression: String,
    pub vms: Vec<String>,
    pub remotes: Vec<String>,
    pub schedules: Vec<ScheduleSpec>,
    /// "failure" / "always" / "never"
    pub report_when: String,
    /// 0 = XO default
    pub concurrency: u32,
    /// Settings of the job being edited (unknown keys are kept)
    pub base_settings: Value,
    /// Schedule ids of the job being edited
    pub old_schedules: Vec<String>,
    /// Smart-mode VM pattern kept as is (the VM list is then ignored)
    pub keep_vms: Option<Value>,
    /// Replication targets kept as is (CR / DR job: retention is `copyRetention`)
    pub keep_srs: Option<Value>,
}

/// XO id pattern as xo-web builds it: one id -> `{id}`, several -> `{id: {__or}}`.
pub fn id_pattern(ids: &[String]) -> Value {
    if ids.len() == 1 {
        json!({ "id": ids[0] })
    } else {
        json!({ "id": { "__or": ids } })
    }
}

/// Reverse of `id_pattern` (None for smart / tag patterns).
pub fn ids_of_pattern(v: &Value) -> Option<Vec<String>> {
    match v.get("id")? {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Object(o) => o.get("__or")?.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()),
        _ => None,
    }
}

impl JobSpec {
    /// Global settings ("" key) with report and concurrency applied, other keys kept.
    pub fn global_settings(&self, timezone: &str) -> Value {
        let mut g = self.base_settings.get("").cloned().filter(|v| v.is_object()).unwrap_or_else(|| json!({}));
        g["reportWhen"] = json!(if self.report_when.is_empty() { "failure" } else { self.report_when.as_str() });
        if self.concurrency > 0 {
            g["concurrency"] = json!(self.concurrency);
        } else if let Some(o) = g.as_object_mut() {
            o.remove("concurrency");
        }
        if g.get("timezone").is_none() && !timezone.is_empty() {
            g["timezone"] = json!(timezone);
        }
        g
    }

    /// Per-schedule settings (retention), keeping the other keys of `existing`.
    pub fn schedule_settings(&self, s: &ScheduleSpec, existing: Option<&Value>) -> Value {
        let mut v = existing.cloned().filter(|v| v.is_object()).unwrap_or_else(|| json!({}));
        if self.keep_srs.is_some() {
            v["copyRetention"] = json!(s.export_retention.max(1));
        }
        if !self.remotes.is_empty() {
            v["exportRetention"] = json!(s.export_retention.max(1));
        }
        v["snapshotRetention"] = json!(s.snapshot_retention);
        let o = v.as_object_mut().expect("object");
        if self.mode == "delta" && s.full_interval > 0 {
            o.insert("fullInterval".into(), json!(s.full_interval));
        } else {
            o.remove("fullInterval");
        }
        v
    }

    fn schedule_obj(s: &ScheduleSpec) -> Value {
        json!({ "cron": s.cron.trim(), "enabled": s.enabled, "name": s.name, "timezone": s.timezone })
    }

    /// `backupNg.createJob` parameters (temporary schedule ids "new-N").
    pub fn create_params(&self) -> Value {
        let tz = self.schedules.first().map(|s| s.timezone.clone()).unwrap_or_default();
        let mut schedules = serde_json::Map::new();
        let mut settings = serde_json::Map::new();
        settings.insert(String::new(), self.global_settings(&tz));
        for (i, s) in self.schedules.iter().enumerate() {
            let tmp = format!("new-{}", i);
            schedules.insert(tmp.clone(), Self::schedule_obj(s));
            settings.insert(tmp, self.schedule_settings(s, None));
        }
        let mut p = json!({
            "name": self.name.trim(),
            "mode": self.mode,
            "vms": self.vms_pattern(),
            "remotes": id_pattern(&self.remotes),
            "schedules": schedules,
            "settings": settings,
        });
        if self.mode == "full" {
            p["compression"] = json!(self.compression);
        }
        p
    }
}

#[derive(Debug, Clone)]
pub struct Partition {
    pub id: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
}

/// Everything the UI shows about the XO server.
#[derive(Debug, Default)]
pub struct XoState {
    pub connected: bool,
    pub connecting: bool,
    pub user: String,
    pub error: Option<String>,
    pub jobs: Vec<Job>,
    pub remotes: Vec<Remote>,
    /// Most recent run first, per VM uuid
    pub runs_by_vm: HashMap<String, Vec<VmRun>>,
    /// Newest first, per VM uuid
    pub points_by_vm: HashMap<String, Vec<RestorePoint>>,
    pub last_refresh: Option<Instant>,
}

impl XoState {
    pub fn last_run(&self, vm_uuid: &str) -> Option<&VmRun> {
        self.runs_by_vm.get(vm_uuid).and_then(|v| v.first())
    }
    pub fn remote_name(&self, id: &str) -> String {
        self.remotes.iter().find(|r| r.id == id).map(|r| r.name.clone()).unwrap_or_else(|| id.to_string())
    }
    pub fn job_name(&self, id: &str) -> String {
        self.jobs.iter().find(|j| j.id == id).map(|j| j.name.clone()).unwrap_or_else(|| id.to_string())
    }
}

// ---------------------------------------------------------------------------
// Parsing (kept free of I/O so it can be unit tested)
// ---------------------------------------------------------------------------

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}
fn i(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).unwrap_or(0)
}

/// `backupNg.getLogs` result (object keyed by log id, or array) -> runs per VM, newest first.
pub fn parse_logs(logs: &Value, jobs: &[Job]) -> HashMap<String, Vec<VmRun>> {
    let items: Vec<&Value> = match logs {
        Value::Object(m) => m.values().collect(),
        Value::Array(a) => a.iter().collect(),
        _ => Vec::new(),
    };
    let mut out: HashMap<String, Vec<VmRun>> = HashMap::new();
    for log in items {
        if log.get("message").and_then(|m| m.as_str()).is_some_and(|m| m != "backup") {
            continue;
        }
        let job_id = s(log, "jobId");
        let job_name = jobs
            .iter()
            .find(|j| j.id == job_id)
            .map(|j| j.name.clone())
            .unwrap_or_else(|| log.get("jobName").and_then(|v| v.as_str()).unwrap_or("").to_string());
        for task in log.get("tasks").and_then(|t| t.as_array()).cloned().unwrap_or_default() {
            let data = task.get("data").cloned().unwrap_or(Value::Null);
            if data.get("type").and_then(|t| t.as_str()) != Some("VM") {
                continue;
            }
            let vm_uuid = s(&data, "id");
            if vm_uuid.is_empty() {
                continue;
            }
            let message = task
                .get("result")
                .and_then(|r| r.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_string();
            out.entry(vm_uuid.clone()).or_default().push(VmRun {
                vm_uuid,
                job_id: job_id.clone(),
                job_name: job_name.clone(),
                state: BackupState::parse(task.get("status").and_then(|v| v.as_str()).unwrap_or("")),
                start_ms: i(&task, "start"),
                end_ms: task.get("end").and_then(|e| e.as_i64()),
                message,
            });
        }
    }
    for runs in out.values_mut() {
        runs.sort_by(|a, b| b.start_ms.cmp(&a.start_ms));
    }
    out
}

/// `backupNg.listVmBackups` result `{remoteId: {vmUuid: [archive]} | null}` -> points per VM.
pub fn parse_backups(v: &Value) -> HashMap<String, Vec<RestorePoint>> {
    let mut out: HashMap<String, Vec<RestorePoint>> = HashMap::new();
    let Some(by_remote) = v.as_object() else { return out };
    for (remote_id, by_vm) in by_remote {
        let Some(by_vm) = by_vm.as_object() else { continue }; // null = listing failed
        for (vm_uuid, archives) in by_vm {
            for a in archives.as_array().cloned().unwrap_or_default() {
                let vm = a.get("vm").cloned().unwrap_or(Value::Null);
                out.entry(vm_uuid.clone()).or_default().push(RestorePoint {
                    id: s(&a, "id"),
                    remote_id: a.get("backupRepository").and_then(|x| x.as_str()).unwrap_or(remote_id).to_string(),
                    vm_uuid: vm_uuid.clone(),
                    vm_name: s(&vm, "name_label"),
                    job_id: s(&a, "jobId"),
                    mode: s(&a, "mode"),
                    size: a.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                    timestamp_ms: i(&a, "timestamp"),
                    with_memory: a.get("withMemory").and_then(|x| x.as_bool()).unwrap_or(false),
                    disks: a
                        .get("disks")
                        .and_then(|d| d.as_array())
                        .map(|d| d.iter().map(|x| BackupDisk { id: s(x, "id"), name: s(x, "name") }).collect())
                        .unwrap_or_default(),
                });
            }
        }
    }
    for pts in out.values_mut() {
        pts.sort_by(|a, b| b.timestamp_ms.cmp(&a.timestamp_ms));
    }
    out
}

pub fn parse_jobs(jobs: &Value, schedules: &Value) -> Vec<Job> {
    let scheds: Vec<&Value> = schedules.as_array().map(|a| a.iter().collect()).unwrap_or_default();
    jobs.as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|j| {
            let id = s(j, "id");
            let mine: Vec<&&Value> = scheds.iter().filter(|x| s(x, "jobId") == id).collect();
            Job {
                schedule_ids: mine.iter().map(|x| s(x, "id")).collect(),
                schedules: mine
                    .iter()
                    .map(|x| Schedule {
                        id: s(x, "id"),
                        name: s(x, "name"),
                        cron: s(x, "cron"),
                        enabled: x.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false),
                        timezone: s(x, "timezone"),
                    })
                    .collect(),
                name: s(j, "name"),
                mode: s(j, "mode"),
                vms: j.get("vms").and_then(ids_of_pattern),
                remotes: j.get("remotes").and_then(ids_of_pattern).unwrap_or_default(),
                // An empty pattern ({id: {__or: []}}) is not a replication target
                has_srs: j.get("srs").and_then(ids_of_pattern).is_some_and(|ids| !ids.is_empty())
                    || j.get("srs").is_some_and(|v| v.is_object() && ids_of_pattern(v).is_none() && v.as_object().is_some_and(|o| !o.is_empty())),
                compression: s(j, "compression"),
                settings: j.get("settings").cloned().unwrap_or(Value::Null),
                vms_raw: j.get("vms").cloned().unwrap_or(Value::Null),
                srs_raw: j.get("srs").cloned().unwrap_or(Value::Null),
                id,
            }
        })
        .collect()
}

pub fn parse_remotes(v: &Value) -> Vec<Remote> {
    v.as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|r| Remote { id: s(r, "id"), name: s(r, "name"), enabled: r.get("enabled").and_then(|e| e.as_bool()).unwrap_or(true) })
        .collect()
}

pub fn parse_partitions(v: &Value) -> Vec<Partition> {
    v.as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|p| Partition {
            id: s(p, "id"),
            name: {
                let n = s(p, "name");
                if n.is_empty() { format!("partition {}", s(p, "id")) } else { n }
            },
            size: p.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
        })
        .collect()
}

/// `backupNg.listFiles` result: object whose keys are names, directories end with '/'.
pub fn parse_files(v: &Value) -> Vec<FileEntry> {
    let mut out: Vec<FileEntry> = match v {
        Value::Object(m) => m.keys().map(|k| FileEntry { is_dir: k.ends_with('/'), name: k.trim_end_matches('/').to_string() }).collect(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|k| FileEntry { is_dir: k.ends_with('/'), name: k.trim_end_matches('/').to_string() })
            .collect(),
        _ => Vec::new(),
    };
    out.retain(|e| !e.name.is_empty() && e.name != "." && e.name != "..");
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

// ---------------------------------------------------------------------------
// JSON-RPC over WebSocket
// ---------------------------------------------------------------------------

type Ws = tungstenite::WebSocket<Box<dyn crate::net::ReadWrite>>;

/// An authenticated XO API connection.
pub struct XoRpc {
    ws: Ws,
    next_id: u64,
}

impl XoRpc {
    /// Connect, upgrade to WebSocket and sign in.
    pub fn connect(cfg: &XoConnect, io_timeout: Duration) -> Result<(Self, String), String> {
        crate::net::set_allow_untrusted(&cfg.host(), cfg.allow_untrusted);
        let (stream, _) = crate::net::connect_url(&cfg.https_base(), io_timeout)?;
        let (ws, _) = tungstenite::client(cfg.ws_url(), stream).map_err(|e| format!("XO WebSocket handshake failed: {}", e))?;
        let mut rpc = XoRpc { ws, next_id: 1 };
        let user = rpc.call("session.signIn", sign_in_params(cfg)).map_err(|e| {
            if cfg.token.is_none() && e.contains("invalid credentials") {
                format!("{} — if the account has two-factor authentication, enter the current 6-digit code", e)
            } else {
                e
            }
        })?;
        let name = user.get("email").and_then(|e| e.as_str()).unwrap_or(&cfg.username).to_string();
        Ok((rpc, name))
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "jsonrpc": "2.0", "method": method, "params": params, "id": id });
        self.ws
            .send(tungstenite::Message::Text(req.to_string()))
            .map_err(|e| format!("{}: send failed: {}", method, e))?;
        loop {
            let msg = self.ws.read().map_err(|e| format!("{}: {}", method, e))?;
            let text = match msg {
                tungstenite::Message::Text(t) => t,
                tungstenite::Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                tungstenite::Message::Close(_) => return Err(format!("{}: connection closed by XO", method)),
                _ => continue,
            };
            let v: Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(_) => continue,
            };
            // XO also pushes notifications ("all" object updates): skip anything that is not our reply.
            if v.get("id").and_then(|x| x.as_u64()) != Some(id) {
                continue;
            }
            if let Some(err) = v.get("error") {
                let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("error");
                let data = err.get("data").map(|d| format!(" ({})", d)).unwrap_or_default();
                return Err(format!("{}: {}{}", method, msg, data));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// `session.signIn` credentials: a token (bypasses 2FA in XO), or
/// email + password with the optional one-time code.
pub fn sign_in_params(cfg: &XoConnect) -> Value {
    if let Some(t) = cfg.token.as_ref().filter(|t| !t.is_empty()) {
        return json!({ "token": t });
    }
    let mut p = json!({ "email": cfg.username, "password": cfg.password });
    if let Some(otp) = cfg.otp.as_ref().map(|o| o.trim()).filter(|o| !o.is_empty()) {
        p["otp"] = json!(otp);
    }
    p
}

/// Lifetime of the temporary token created after a password + 2FA login.
const TEMP_TOKEN_LIFETIME: &str = "8 hours";

// ---------------------------------------------------------------------------
// Worker
// ---------------------------------------------------------------------------

pub enum XoCommand {
    Connect(XoConnect),
    Disconnect,
    Refresh,
    ListPartitions { remote: String, disk: String },
    ListFiles { remote: String, disk: String, partition: Option<String>, path: String },
}

pub enum XoEvent {
    Connected { user: String },
    ConnectionFailed(String),
    Disconnected,
    Data { jobs: Vec<Job>, remotes: Vec<Remote>, runs: HashMap<String, Vec<VmRun>>, points: HashMap<String, Vec<RestorePoint>> },
    Partitions { disk: String, result: Result<Vec<Partition>, String> },
    Files { path: String, result: Result<Vec<FileEntry>, String> },
    /// Result of a long operation run on its own connection
    OpDone { what: String, result: Result<String, String> },
}

pub struct XoClient {
    tx: Sender<XoCommand>,
    rx: Receiver<XoEvent>,
    events: Sender<XoEvent>,
    cfg: std::sync::Arc<std::sync::Mutex<Option<XoConnect>>>,
}

/// How far back backup logs are read for the per-VM status.
const LOG_WINDOW_MS: i64 = 14 * 24 * 3600 * 1000;
const REFRESH_EVERY: Duration = Duration::from_secs(60);

impl Default for XoClient {
    fn default() -> Self {
        Self::new()
    }
}

impl XoClient {
    pub fn new() -> Self {
        let (tx, cmd_rx) = channel();
        let (ev_tx, rx) = channel();
        let events = ev_tx.clone();
        let cfg = std::sync::Arc::new(std::sync::Mutex::new(None));
        let cfg_w = cfg.clone();
        thread::spawn(move || worker(cmd_rx, ev_tx, cfg_w));
        Self { tx, rx, events, cfg }
    }

    pub fn send(&self, cmd: XoCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn poll(&self) -> Vec<XoEvent> {
        self.rx.try_iter().collect()
    }

    /// Run a long operation (restore, run job, file download) on a separate
    /// connection so the status view keeps refreshing.
    fn spawn_op(&self, what: String, op: impl FnOnce(&mut XoRpc, &XoConnect) -> Result<String, String> + Send + 'static) {
        let Some(cfg) = self.cfg.lock().ok().and_then(|c| c.clone()) else {
            let _ = self.events.send(XoEvent::OpDone { what, result: Err("Xen Orchestra not connected".into()) });
            return;
        };
        let events = self.events.clone();
        thread::spawn(move || {
            let result = XoRpc::connect(&cfg, Duration::from_secs(6 * 3600)).and_then(|(mut rpc, _)| op(&mut rpc, &cfg));
            let _ = events.send(XoEvent::OpDone { what, result });
        });
    }

    /// Restore a backup as a NEW VM on `sr` (the original VM is untouched).
    /// `new_macs`: give the VIFs new MAC addresses (same setting as the XO web UI).
    pub fn restore_vm(&self, backup_id: String, sr_uuid: String, label: String, new_macs: bool) {
        self.spawn_op(format!("Restore of {}", label), move |rpc, _| {
            let r = rpc.call("backupNg.importVmBackup", restore_params(&backup_id, &sr_uuid, new_macs))?;
            Ok(format!("restored as new VM {}", r.as_str().unwrap_or(&r.to_string())))
        });
    }

    /// Create or update a backup job and its schedules (as xo-web does).
    pub fn save_job(&self, spec: JobSpec) {
        let what = format!("Backup job '{}'", spec.name.trim());
        self.spawn_op(what, move |rpc, _| save_job(rpc, &spec));
    }

    /// Delete a backup job. Its schedules are deleted first: `backupNg.deleteJob`
    /// does not remove them (xo-server backups-ng mixin).
    pub fn delete_job(&self, id: String, name: String, schedule_ids: Vec<String>) {
        self.spawn_op(format!("Delete backup job '{}'", name), move |rpc, _| {
            for sid in &schedule_ids {
                rpc.call("schedule.delete", json!({ "id": sid }))?;
            }
            rpc.call("backupNg.deleteJob", json!({ "id": id }))?;
            Ok("deleted".into())
        });
    }

    /// Start a backup job for a single VM.
    pub fn run_job(&self, job_id: String, schedule_id: String, vm_uuid: String, label: String) {
        self.spawn_op(format!("Backup of {}", label), move |rpc, _| {
            rpc.call("backupNg.runJob", json!({ "id": job_id, "schedule": schedule_id, "vm": vm_uuid }))?;
            Ok("backup job finished".into())
        });
    }

    /// Download files / folders from a backup disk as an archive into `dest_dir`.
    pub fn fetch_files(&self, remote: String, disk: String, partition: Option<String>, paths: Vec<String>, format: String, dest_dir: std::path::PathBuf) {
        self.spawn_op(format!("File restore ({} item(s))", paths.len()), move |rpc, cfg| {
            let mut params = json!({ "remote": remote, "disk": disk, "paths": paths, "format": format });
            if let Some(p) = partition {
                params["partition"] = json!(p);
            }
            let r = rpc.call("backupNg.fetchFiles", params)?;
            let url = r.get("$getFrom").and_then(|u| u.as_str()).ok_or("XO returned no download URL")?.to_string();
            download(&cfg.https_base(), &url, &dest_dir)
        });
    }
}

/// Stream the one-time download URL returned by `fetchFiles` to a file.
fn download(base: &str, get_from: &str, dest_dir: &std::path::Path) -> Result<String, String> {
    let url = if get_from.starts_with("http") { get_from.to_string() } else { format!("{}{}", base, get_from) };
    let name = get_from.rsplit('/').next().map(|n| percent_decode(n)).unwrap_or_else(|| "restore.tgz".into());
    let name: String = name.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '\0')).collect();
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let target = dest_dir.join(if name.is_empty() { "restore.tgz".to_string() } else { name });
    let (mut stream, body) = crate::xenapi::transfer::http_get(&url)?;
    let mut file = std::fs::File::create(&target).map_err(|e| format!("cannot create {:?}: {}", target, e))?;
    let mut reader: Box<dyn std::io::Read> = if body.chunked {
        Box::new(crate::xenapi::transfer::ChunkedReader::new(&mut stream))
    } else if let Some(len) = body.content_length {
        Box::new(std::io::Read::take(&mut stream, len))
    } else {
        Box::new(&mut stream)
    };
    let n = std::io::copy(&mut reader, &mut file).map_err(|e| format!("download interrupted: {}", e))?;
    Ok(format!("saved {} ({} KB)", target.display(), n / 1024))
}

impl JobSpec {
    /// `vms` pattern: the kept smart pattern, or the fixed list.
    pub fn vms_pattern(&self) -> Value {
        self.keep_vms.clone().unwrap_or_else(|| id_pattern(&self.vms))
    }
}

fn save_job(rpc: &mut XoRpc, spec: &JobSpec) -> Result<String, String> {
    if (spec.vms.is_empty() && spec.keep_vms.is_none()) || (spec.remotes.is_empty() && spec.keep_srs.is_none()) || spec.schedules.is_empty() {
        return Err("select at least one VM, one remote and one schedule".into());
    }
    let Some(id) = spec.id.clone() else {
        let r = rpc.call("backupNg.createJob", spec.create_params())?;
        return Ok(format!("created ({})", r.as_str().unwrap_or("")));
    };
    // Edit: schedules first (delete, update, create), then the job with the re-keyed settings
    let mut settings = spec.base_settings.as_object().cloned().unwrap_or_default();
    let tz = spec.schedules.first().map(|s| s.timezone.clone()).unwrap_or_default();
    settings.insert(String::new(), spec.global_settings(&tz));
    let kept: Vec<&String> = spec.schedules.iter().filter_map(|s| s.id.as_ref()).collect();
    for old in &spec.old_schedules {
        if !kept.contains(&old) {
            rpc.call("schedule.delete", json!({ "id": old }))?;
            settings.remove(old);
        }
    }
    for s in &spec.schedules {
        let sid = match &s.id {
            Some(sid) => {
                let mut p = JobSpec::schedule_obj(s);
                p["id"] = json!(sid);
                rpc.call("schedule.set", p)?;
                sid.clone()
            }
            None => {
                let mut p = JobSpec::schedule_obj(s);
                p["jobId"] = json!(id);
                let r = rpc.call("schedule.create", p)?;
                r.get("id").and_then(|v| v.as_str()).map(String::from).or_else(|| r.as_str().map(String::from)).ok_or("schedule.create returned no id")?
            }
        };
        let cur = settings.get(&sid).cloned();
        settings.insert(sid, spec.schedule_settings(s, cur.as_ref()));
    }
    let mut p = json!({
        "id": id,
        "name": spec.name.trim(),
        "mode": spec.mode,
        "vms": spec.vms_pattern(),
        "settings": settings,
    });
    if !spec.remotes.is_empty() {
        p["remotes"] = id_pattern(&spec.remotes);
    }
    if let Some(srs) = &spec.keep_srs {
        p["srs"] = srs.clone();
    }
    if spec.mode == "full" {
        p["compression"] = json!(spec.compression);
    }
    rpc.call("backupNg.editJob", p)?;
    Ok("saved".into())
}

/// IANA time zone of this computer (for new schedules), "UTC" if unknown.
pub fn local_timezone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':').to_string();
        if tz.contains('/') {
            return tz;
        }
    }
    if let Ok(t) = std::fs::read_to_string("/etc/timezone") {
        let t = t.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Ok(p) = std::fs::read_link("/etc/localtime") {
        let p = p.to_string_lossy().into_owned();
        if let Some(i) = p.find("zoneinfo/") {
            return p[i + "zoneinfo/".len()..].to_string();
        }
    }
    "UTC".into()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn fetch_all(rpc: &mut XoRpc) -> Result<XoEvent, String> {
    let jobs = parse_jobs(&rpc.call("backupNg.getAllJobs", json!({}))?, &rpc.call("schedule.getAll", json!({})).unwrap_or(Value::Null));
    let remotes = parse_remotes(&rpc.call("remote.getAll", json!({}))?);
    let logs = rpc.call("backupNg.getLogs", json!({ "after": now_ms() - LOG_WINDOW_MS }))?;
    let runs = parse_logs(&logs, &jobs);
    let ids: Vec<String> = remotes.iter().filter(|r| r.enabled).map(|r| r.id.clone()).collect();
    let points = if ids.is_empty() { HashMap::new() } else { parse_backups(&rpc.call("backupNg.listVmBackups", json!({ "remotes": ids }))?) };
    Ok(XoEvent::Data { jobs, remotes, runs, points })
}

fn worker(rx: Receiver<XoCommand>, tx: Sender<XoEvent>, shared_cfg: std::sync::Arc<std::sync::Mutex<Option<XoConnect>>>) {
    let mut rpc: Option<XoRpc> = None;
    // Token created by this app after a password (+ 2FA) login, revoked on disconnect
    let mut temp_token: Option<String> = None;
    let revoke = |rpc: &mut Option<XoRpc>, temp: &mut Option<String>| {
        if let (Some(r), Some(t)) = (rpc.as_mut(), temp.take()) {
            let _ = r.call("token.deleteOwn", json!({ "tokens": [t] }));
        }
    };
    let mut last = Instant::now() - REFRESH_EVERY;
    loop {
        let cmd = rx.recv_timeout(Duration::from_secs(5));
        match cmd {
            Ok(XoCommand::Connect(cfg)) => {
                revoke(&mut rpc, &mut temp_token);
                rpc = None;
                match XoRpc::connect(&cfg, Duration::from_secs(120)) {
                    Ok((mut r, user)) => {
                        // Restore / file download / run job open their own connection.
                        // After a password login (the 2FA code is single-use) they sign in
                        // with a short-lived token instead, revoked on disconnect.
                        let mut op_cfg = cfg.clone();
                        op_cfg.otp = None;
                        if cfg.token.is_none() {
                            match r.call(
                                "token.create",
                                json!({ "description": "inXpire Hypervisor Control (temporary session)", "expiresIn": TEMP_TOKEN_LIFETIME }),
                            ) {
                                Ok(v) => {
                                    if let Some(t) = v.as_str() {
                                        temp_token = Some(t.to_string());
                                        op_cfg.token = Some(t.to_string());
                                    }
                                }
                                Err(e) => {
                                    let _ = tx.send(XoEvent::OpDone {
                                        what: "Temporary XO token".into(),
                                        result: Err(format!("{} — restores and downloads may ask for a new 2FA code", e)),
                                    });
                                }
                            }
                        }
                        if let Ok(mut c) = shared_cfg.lock() {
                            *c = Some(op_cfg);
                        }
                        let _ = tx.send(XoEvent::Connected { user });
                        rpc = Some(r);
                        last = Instant::now() - REFRESH_EVERY;
                    }
                    Err(e) => {
                        let _ = tx.send(XoEvent::ConnectionFailed(e));
                    }
                }
            }
            Ok(XoCommand::Disconnect) => {
                revoke(&mut rpc, &mut temp_token);
                if let Some(mut r) = rpc.take() {
                    let _ = r.call("session.signOut", json!({}));
                    let _ = r.ws.close(None);
                }
                if let Ok(mut c) = shared_cfg.lock() {
                    *c = None;
                }
                let _ = tx.send(XoEvent::Disconnected);
            }
            Ok(XoCommand::Refresh) => last = Instant::now() - REFRESH_EVERY,
            Ok(XoCommand::ListPartitions { remote, disk }) => {
                let result = match rpc.as_mut() {
                    Some(r) => r.call("backupNg.listPartitions", json!({ "remote": remote, "disk": disk })).map(|v| parse_partitions(&v)),
                    None => Err("Xen Orchestra not connected".into()),
                };
                let _ = tx.send(XoEvent::Partitions { disk, result });
            }
            Ok(XoCommand::ListFiles { remote, disk, partition, path }) => {
                let mut params = json!({ "remote": remote, "disk": disk, "path": path });
                if let Some(p) = partition {
                    params["partition"] = json!(p);
                }
                let result = match rpc.as_mut() {
                    Some(r) => r.call("backupNg.listFiles", params).map(|v| parse_files(&v)),
                    None => Err("Xen Orchestra not connected".into()),
                };
                let _ = tx.send(XoEvent::Files { path, result });
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // App closing: do not leave the temporary token behind.
                revoke(&mut rpc, &mut temp_token);
                break;
            }
        }
        if last.elapsed() >= REFRESH_EVERY {
            if let Some(r) = rpc.as_mut() {
                last = Instant::now();
                match fetch_all(r) {
                    Ok(ev) => {
                        let _ = tx.send(ev);
                    }
                    Err(e) => {
                        rpc = None;
                        let _ = tx.send(XoEvent::ConnectionFailed(format!("lost connection: {}", e)));
                    }
                }
            }
        }
    }
}

/// Fake backup data for screenshots / demos (`--demo-xo`).
#[cfg(test)]
pub fn demo_state(vms: &[(String, String)]) -> XoState {
    let now = now_ms();
    let mut st = XoState { connected: true, user: "admin@example.com".into(), last_refresh: Some(Instant::now()), ..Default::default() };
    st.jobs = vec![Job {
        id: "job-1".into(),
        name: "Nightly delta".into(),
        mode: "delta".into(),
        schedule_ids: vec!["sch-1".into()],
        vms: Some(vms.iter().take(3).map(|(u, _)| u.clone()).collect()),
        remotes: vec!["rem-1".into()],
        has_srs: false,
        compression: String::new(),
        schedules: vec![Schedule { id: "sch-1".into(), name: "nightly".into(), cron: "0 1 * * *".into(), enabled: true, timezone: "Europe/Rome".into() }],
        settings: json!({"": {"reportWhen": "failure", "concurrency": 2}, "sch-1": {"exportRetention": 14, "snapshotRetention": 0, "fullInterval": 7}}),
        vms_raw: Value::Null,
        srs_raw: Value::Null,
    }];
    st.remotes = vec![Remote { id: "rem-1".into(), name: "NFS backup repository".into(), enabled: true }];
    for (n, (uuid, name)) in vms.iter().enumerate() {
        let state = match n % 4 {
            0 => BackupState::Success,
            1 => BackupState::Failure,
            2 => BackupState::Running,
            _ => BackupState::Success,
        };
        let message = if state == BackupState::Failure { "VDI_IO_ERROR: snapshot failed".to_string() } else { String::new() };
        st.runs_by_vm.insert(uuid.clone(), vec![VmRun {
            vm_uuid: uuid.clone(), job_id: "job-1".into(), job_name: "Nightly delta".into(), state,
            start_ms: now - 3_600_000 * (n as i64 + 1), end_ms: None, message,
        }]);
        st.points_by_vm.insert(uuid.clone(), (0..5).map(|d| RestorePoint {
            id: format!("bk-{}-{}", n, d), remote_id: "rem-1".into(), vm_uuid: uuid.clone(), vm_name: name.clone(),
            job_id: "job-1".into(), mode: if d % 3 == 0 { "full".into() } else { "delta".into() },
            size: 8_000_000_000 + d * 750_000_000, timestamp_ms: now - 86_400_000 * d as i64, with_memory: false,
            disks: vec![BackupDisk { id: format!("/xo-vm-backups/{}/vdis/disk0.vhd", uuid), name: "System disk".into() }],
        }).collect());
    }
    st
}

#[cfg(test)]
mod tests {
    use super::{id_pattern, ids_of_pattern, JobSpec, ScheduleSpec};
    use serde_json::json;

    #[test]
    fn patterns_like_xo_web() {
        assert_eq!(id_pattern(&["a".into()]), json!({"id": "a"}));
        assert_eq!(id_pattern(&["a".into(), "b".into()]), json!({"id": {"__or": ["a", "b"]}}));
        assert_eq!(ids_of_pattern(&json!({"id": "a"})), Some(vec!["a".to_string()]));
        assert_eq!(ids_of_pattern(&json!({"id": {"__or": ["a", "b"]}})).map(|v| v.len()), Some(2));
        assert_eq!(ids_of_pattern(&json!({"tags": {"__or": ["prod"]}})), None);
        // a backup job saved with an empty srs pattern stays editable
        let jobs = super::parse_jobs(
            &json!([{"id": "j", "name": "n", "mode": "delta", "vms": {"id": "vm1"}, "remotes": {"id": "r1"}, "srs": {"id": {"__or": []}}}]),
            &json!([]),
        );
        assert!(jobs[0].editable(), "{:?}", jobs[0].edit_block_reason());
        let smart = super::parse_jobs(&json!([{"id": "j", "mode": "full", "vms": {"type": "VM", "$pool": {"__or": ["p"]}}, "remotes": {"id": "r1"}}]), &json!([]));
        assert!(smart[0].editable(), "smart jobs are editable (pattern kept)");
        let spec = JobSpec { keep_vms: Some(smart[0].vms_raw.clone()), ..Default::default() };
        assert_eq!(spec.vms_pattern(), json!({"type": "VM", "$pool": {"__or": ["p"]}}));
        // replication: copyRetention, no exportRetention without remotes
        let cr = JobSpec { mode: "delta".into(), keep_srs: Some(json!({"id": "sr1"})), ..Default::default() };
        let v = cr.schedule_settings(&ScheduleSpec { export_retention: 5, ..Default::default() }, None);
        assert_eq!(v["copyRetention"], 5);
        assert!(v.get("exportRetention").is_none());
    }

    #[test]
    fn create_params_rekeyed_settings() {
        let spec = JobSpec {
            name: "Nightly".into(),
            mode: "delta".into(),
            vms: vec!["vm1".into(), "vm2".into()],
            remotes: vec!["r1".into()],
            schedules: vec![ScheduleSpec { name: "n".into(), cron: "0 1 * * *".into(), enabled: true, timezone: "Europe/Rome".into(), export_retention: 7, snapshot_retention: 0, full_interval: 10, id: None }],
            report_when: "failure".into(),
            base_settings: json!({}),
            ..Default::default()
        };
        let p = spec.create_params();
        assert_eq!(p["remotes"], json!({"id": "r1"}));
        assert_eq!(p["schedules"]["new-0"]["cron"], "0 1 * * *");
        assert_eq!(p["settings"]["new-0"]["exportRetention"], 7);
        assert_eq!(p["settings"]["new-0"]["fullInterval"], 10);
        assert_eq!(p["settings"][""]["reportWhen"], "failure");
        assert_eq!(p["settings"][""]["timezone"], "Europe/Rome");
        assert!(p.get("compression").is_none(), "compression is for full mode only");
        // unknown keys of an edited job are kept
        let edit = JobSpec { base_settings: json!({"": {"offlineBackup": true}}), mode: "full".into(), ..spec };
        assert_eq!(edit.global_settings("UTC")["offlineBackup"], true);
        let kept = edit.schedule_settings(&edit.schedules[0], Some(&json!({"healthCheckSr": "sr1", "fullInterval": 3})));
        assert_eq!(kept["healthCheckSr"], "sr1");
        assert!(kept.get("fullInterval").is_none());
    }

    #[test]
    fn restore_params_new_macs() {
        let p = super::restore_params("b1", "sr1", true);
        assert_eq!(p["settings"]["newMacAddresses"], true);
        assert_eq!(p["id"], "b1");
        assert_eq!(p["sr"], "sr1");
        assert_eq!(super::restore_params("b1", "sr1", false)["settings"]["newMacAddresses"], false);
    }

    use super::*;

    #[test]
    fn test_parse_logs_latest_first() {
        let jobs = vec![Job { id: "j1".into(), name: "Nightly".into(), mode: "delta".into(), schedule_ids: vec![], vms: None, remotes: vec![], has_srs: false, compression: String::new(), schedules: vec![], settings: Value::Null, vms_raw: Value::Null, srs_raw: Value::Null }];
        let logs = json!({
            "a": {"message": "backup", "jobId": "j1", "status": "failure", "tasks": [
                {"data": {"type": "VM", "id": "vm-1"}, "status": "failure", "start": 100, "end": 150, "result": {"message": "SR full"}}
            ]},
            "b": {"message": "backup", "jobId": "j1", "status": "success", "tasks": [
                {"data": {"type": "VM", "id": "vm-1"}, "status": "success", "start": 200, "end": 260},
                {"data": {"type": "VM", "id": "vm-2"}, "status": "pending", "start": 210}
            ]},
            "c": {"message": "restore", "tasks": []}
        });
        let runs = parse_logs(&logs, &jobs);
        assert_eq!(runs["vm-1"].len(), 2);
        assert_eq!(runs["vm-1"][0].state, BackupState::Success);
        assert_eq!(runs["vm-1"][1].message, "SR full");
        assert_eq!(runs["vm-2"][0].state, BackupState::Running);
        assert_eq!(runs["vm-1"][0].job_name, "Nightly");
    }

    #[test]
    fn test_parse_backups_and_files() {
        let v = json!({
            "r1": {"vm-1": [
                {"id": "old", "timestamp": 1, "mode": "delta", "size": 10, "jobId": "j1", "vm": {"name_label": "web"}, "disks": [{"id": "/xo/vdi1.vhd", "name": "disk0"}]},
                {"id": "new", "timestamp": 5, "mode": "full", "size": 20, "jobId": "j1", "vm": {"name_label": "web"}, "disks": []}
            ]},
            "r2": null
        });
        let p = parse_backups(&v);
        assert_eq!(p["vm-1"][0].id, "new");
        assert_eq!(p["vm-1"][1].disks[0].id, "/xo/vdi1.vhd");
        assert_eq!(p["vm-1"][0].remote_id, "r1");

        let files = parse_files(&json!({"etc/": {}, "boot.log": {}, "Bin/": {}, "./": {}}));
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["Bin", "etc", "boot.log"]);
        assert!(files[0].is_dir && !files[2].is_dir);
    }

    #[test]
    fn test_sign_in_params() {
        let mut c = XoConnect { address: "x".into(), username: "me@x".into(), password: "pw".into(), otp: None, token: None, allow_untrusted: false };
        assert_eq!(sign_in_params(&c), json!({ "email": "me@x", "password": "pw" }));
        c.otp = Some(" 123456 ".into());
        assert_eq!(sign_in_params(&c)["otp"], "123456");
        c.token = Some("tok".into());
        assert_eq!(sign_in_params(&c), json!({ "token": "tok" }));
        assert!(!format!("{:?}", c).contains("tok"), "token must not appear in Debug output");
    }

    #[test]
    fn test_jobs_and_urls() {
        let jobs = parse_jobs(&json!([{"id": "j1", "name": "N", "mode": "delta"}]), &json!([{"id": "s1", "jobId": "j1"}, {"id": "s2", "jobId": "x"}]));
        assert_eq!(jobs[0].schedule_ids, vec!["s1"]);
        let c = XoConnect { address: "xo.example.local:8443/".into(), username: "a".into(), password: "p".into(), otp: None, token: None, allow_untrusted: true };
        assert_eq!(c.ws_url(), "wss://xo.example.local:8443/api/");
        assert_eq!(c.host(), "xo.example.local");
        assert!(!format!("{:?}", c).contains('p') || !format!("{:?}", c).contains("password"));
        assert_eq!(percent_decode("restore_2026%20x.tgz"), "restore_2026 x.tgz");
    }
}
