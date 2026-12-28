//! Proxmox VE backend (phase 1: read-only view + power operations).
//!
//! It runs inside the pool worker of `xenapi` and speaks the same protocol
//! (`XenCommand` in, `XenEvent` out), so the UI treats a Proxmox cluster like
//! any other pool. Commands the backend does not implement yet answer with a
//! clear error instead of being sent to XAPI.

pub mod admin;
pub mod api;
pub mod cluster;
pub mod extra;
pub mod guest;
pub mod map;
pub mod node;
pub mod rrd;

use crate::model::PowerStage;
use crate::xenapi::{ConnectConfig, XenCommand, XenEvent};
use api::{enc, Api, Login};
pub use extra::{CreateSpec, Extra};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Live Proxmox sessions by connection address ("host:port"), so the console
/// can ask for VNC tickets with the same authentication.
static SESSIONS: Mutex<Option<HashMap<String, Api>>> = Mutex::new(None);

pub fn session_for(address: &str) -> Option<Api> {
    SESSIONS.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(address).cloned()
}

fn set_session(address: &str, api: Option<Api>) {
    let mut g = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    match api {
        Some(a) => {
            m.insert(address.to_string(), a);
        }
        None => {
            m.remove(address);
        }
    }
}

/// API path of the console of a guest or node record (`None` if not Proxmox).
/// Guests: `pve:qemu:<id>` / `pve:lxc:<id>` on `pve:node:<n>`; node shell: `pve:shell:<n>`.
pub fn console_path(vm_ref: &str, host_ref: &str) -> Option<String> {
    if let Some(node) = vm_ref.strip_prefix("pve:shell:") {
        let mut up = UPGRADE_SHELL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = up.iter().position(|n| n == node) {
            up.remove(i);
            // the next node shell runs `pveupgrade` (apt dist-upgrade) instead of a login shell
            return Some(format!("/nodes/{}{}", enc(node), UPGRADE_MARK));
        }
        return Some(format!("/nodes/{}", enc(node)));
    }
    let (kind, vmid) = map::parse_vm_ref(vm_ref)?;
    let node = map::parse_host_ref(host_ref)?;
    Some(format!("/nodes/{}/{}/{}", enc(node), kind, vmid))
}

/// Nodes whose next shell console should run the package upgrade.
static UPGRADE_SHELL: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Suffix of a console path asking `vncshell` for `cmd=upgrade`.
pub const UPGRADE_MARK: &str = "#upgrade";

/// Make the next shell console of `node` an upgrade shell.
pub fn request_upgrade_shell(node: &str) {
    let mut up = UPGRADE_SHELL.lock().unwrap_or_else(|e| e.into_inner());
    if !up.iter().any(|n| n == node) {
        up.push(node.to_string());
    }
}

/// Default port of the Proxmox VE API / web UI.
pub const DEFAULT_PORT: u16 = 8006;
const REFRESH: Duration = Duration::from_secs(5);
/// Node details, networks and guest configurations change rarely.
const SLOW_REFRESH: Duration = Duration::from_secs(30);
const TASK_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// An agent is asked again for its version after this time.
const AGENT_INFO_REFRESH: Duration = Duration::from_secs(180);

/// Data refreshed on the slow cycle.
#[derive(Default)]
struct Slow {
    at: Option<Instant>,
    versions: HashMap<String, String>,
    node_status: HashMap<String, Value>,
    node_networks: HashMap<String, Value>,
    vm_configs: HashMap<String, Value>,
    snapshots: HashMap<String, Value>,
    guest_net: HashMap<String, Vec<map::GuestIface>>,
    agents: HashMap<String, crate::model::GuestAgent>,
    /// Version and distribution told by each agent, and when
    agent_info: HashMap<String, (Instant, String, String)>,
    extra: Extra,
}

/// Run a Proxmox session until `Disconnect` or a new `Connect`; the latter is
/// returned so the caller can handle it (it may be an XCP-ng pool).
pub fn run(cfg: ConnectConfig, cmd_rx: &Receiver<XenCommand>, event_tx: &Sender<XenEvent>) -> Option<XenCommand> {
    let host = cfg.host.trim().to_string();
    crate::net::set_allow_untrusted(&host, cfg.allow_untrusted_certs);
    let api = match Api::login(&host, cfg.port, &cfg.username, &cfg.password, &cfg.otp) {
        Ok(Login::Ok(api)) => api,
        Ok(Login::NeedOtp) => {
            let _ = event_tx.send(XenEvent::ConnectionFailed(
                "This Proxmox account uses two-factor authentication: enter the current 2FA code in the connection dialog.".into(),
            ));
            return None;
        }
        Err(e) => {
            let _ = event_tx.send(XenEvent::ConnectionFailed(format!("Proxmox login failed: {}", e)));
            return None;
        }
    };
    let address = format!("{}:{}", host, cfg.port);
    set_session(&address, Some(api.clone()));
    let _ = event_tx.send(XenEvent::Connected {
        session_id: "pve".into(),
        address: address.clone(),
        is_slave_redirected: false,
        api_url: Api::base_for(&host, cfg.port),
    });

    let ctx = Ctx { api: api.clone(), placement: Arc::default(), dirty: Arc::default(), events: event_tx.clone() };
    let (ops_tx, ops_rx) = std::sync::mpsc::channel::<XenCommand>();
    {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(cmd) = ops_rx.recv() {
                handle_op(&ctx, cmd);
            }
        });
    }

    let mut slow = Slow::default();
    let mut link = crate::xenapi::LinkWatch::default();
    if let Err(e) = refresh(&ctx, &host, &mut slow) {
        let _ = event_tx.send(XenEvent::Error(format!("Proxmox refresh failed: {}", e)));
    }
    // The server refused the login: nothing more is sent until the user connects again
    let mut refused = false;
    loop {
        match cmd_rx.recv_timeout(REFRESH) {
            Ok(XenCommand::Disconnect) => {
                set_session(&address, None);
                let _ = event_tx.send(XenEvent::Disconnected);
                return None;
            }
            Ok(c @ XenCommand::Connect(_)) => {
                set_session(&address, None);
                return Some(c);
            }
            Ok(cmd) if refused => crate::xenapi::not_sent(cmd, event_tx),
            Err(RecvTimeoutError::Timeout) if refused => {}
            Ok(XenCommand::RefreshRecords) | Err(RecvTimeoutError::Timeout) => {
                // An operation changed configurations: reload them now
                if ctx.dirty.swap(false, Ordering::Relaxed) {
                    slow.at = None;
                }
                // Each refresh also checks that the cluster answers; while lost, a quick TCP check first
                let r = if link.is_lost() && !crate::xenapi::reachable(api.base()) {
                    Err(api::CheckError::Temporary("host not reachable".to_string()))
                } else {
                    api.check(&cfg.username, &cfg.password, &mut || refresh(&ctx, &host, &mut slow))
                };
                match r {
                    Ok(()) => {
                        if let Some(ev) = link.ok() {
                            let _ = event_tx.send(ev);
                        }
                    }
                    Err(api::CheckError::Refused(why)) => {
                        refused = true;
                        set_session(&address, None);
                        let _ = event_tx.send(XenEvent::LoginRefused(why));
                    }
                    Err(api::CheckError::Temporary(e)) => {
                        if let Some(ev) = link.failed(&e) {
                            let _ = event_tx.send(ev);
                        } else if !link.is_lost() {
                            let _ = event_tx.send(XenEvent::Error(format!(
                                "Proxmox did not answer (check {} of {}): {}",
                                link.failures(),
                                crate::xenapi::LINK_ATTEMPTS,
                                e
                            )));
                        }
                    }
                }
            }
            Ok(cmd @ (XenCommand::VmPower { .. } | XenCommand::VmPowerMany { .. })) => {
                // Power commands never wait behind other operations
                let ctx = ctx.clone();
                std::thread::spawn(move || handle_op(&ctx, cmd));
            }
            Ok(cmd) => {
                let _ = ops_tx.send(cmd);
            }
            Err(RecvTimeoutError::Disconnected) => {
                set_session(&address, None);
                return None;
            }
        }
    }
}

/// Shared by the refresh loop and the ops thread.
#[derive(Clone)]
struct Ctx {
    api: Api,
    /// VM ref -> (node, running), kept current by the refresh
    placement: Arc<Mutex<HashMap<String, (String, bool)>>>,
    /// Set by an operation that changed configurations (slow data reloaded)
    dirty: Arc<AtomicBool>,
    events: Sender<XenEvent>,
}

fn sv(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}
/// A Proxmox property string (`a=1,b=2`) that the API may return either as text
/// or already parsed into an object (e.g. `prune-backups` of backup jobs).
fn prop_str(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::Object(m)) => m
            .iter()
            .filter_map(|(key, val)| {
                let val = match val {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
                    _ => return None,
                };
                Some(format!("{}={}", key, val))
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => sv(v, k),
    }
}
fn uv(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

/// Reload everything; Err when the cluster did not answer (nothing is dispatched then).
fn refresh(ctx: &Ctx, login_host: &str, slow: &mut Slow) -> Result<(), String> {
    let api = &ctx.api;
    let resources = api.get("/cluster/resources")?;
    let cluster_status = api.get("/cluster/status").unwrap_or(Value::Null);
    let tasks = api.get("/cluster/tasks").unwrap_or(Value::Null);

    let list = resources.as_array().cloned().unwrap_or_default();
    {
        let mut p = ctx.placement.lock().unwrap_or_else(|e| e.into_inner());
        p.clear();
        for g in &list {
            let kind = sv(g, "type");
            if kind == "qemu" || kind == "lxc" {
                p.insert(map::vm_ref(&kind, uv(g, "vmid")), (sv(g, "node"), sv(g, "status") == "running"));
            }
        }
    }

    if slow.at.map(|t| t.elapsed() >= SLOW_REFRESH).unwrap_or(true) {
        slow.at = Some(Instant::now());
        for n in list.iter().filter(|e| sv(e, "type") == "node" && sv(e, "status") == "online") {
            let node = sv(n, "node");
            let e = enc(&node);
            if let Ok(v) = api.get(&format!("/nodes/{}/version", e)) {
                slow.versions.insert(node.clone(), sv(&v, "version"));
            }
            if let Ok(st) = api.get(&format!("/nodes/{}/status", e)) {
                slow.node_status.insert(node.clone(), st);
            }
            if let Ok(net) = api.get(&format!("/nodes/{}/network", e)) {
                slow.node_networks.insert(node.clone(), net);
            }
        }
        let mut cfgs = HashMap::new();
        let mut snaps = HashMap::new();
        let mut guest_net = HashMap::new();
        let mut agents = HashMap::new();
        let mut agent_info = HashMap::new();
        for g in &list {
            let kind = sv(g, "type");
            if kind != "qemu" && kind != "lxc" {
                continue;
            }
            let (vmid, node) = (uv(g, "vmid"), sv(g, "node"));
            let running = sv(g, "status") == "running";
            if let Ok(c) = api.get(&format!("/nodes/{}/{}/{}/config", enc(&node), kind, vmid)) {
                // Runtime addresses: QEMU guest agent (only if enabled) or the container's interfaces
                if running && kind == "qemu" {
                    use crate::model::GuestAgent;
                    let agent = if !agent_enabled(&c) {
                        GuestAgent::Disabled
                    } else if let Ok(v) = api.get(&format!("/nodes/{}/qemu/{}/agent/network-get-interfaces", enc(&node), vmid)) {
                        let vref = map::vm_ref(&kind, vmid);
                        guest_net.insert(vref.clone(), map::parse_agent_ifaces(&v));
                        let info = match slow.agent_info.remove(&vref) {
                            Some(i) if i.0.elapsed() < AGENT_INFO_REFRESH => i,
                            _ => {
                                let ask = |cmd: &str| api.get(&format!("/nodes/{}/qemu/{}/agent/{}", enc(&node), vmid, cmd)).unwrap_or_default();
                                let (version, distro) = map::parse_agent_info(&ask("info"), &ask("get-osinfo"));
                                (Instant::now(), version, distro)
                            }
                        };
                        let version = info.1.clone();
                        agent_info.insert(vref, info);
                        GuestAgent::Running(version)
                    } else {
                        GuestAgent::NoAnswer
                    };
                    agents.insert(map::vm_ref(&kind, vmid), agent);
                }
                cfgs.insert(map::vm_ref(&kind, vmid), c);
            }
            if running && kind == "lxc" {
                if let Ok(v) = api.get(&format!("/nodes/{}/lxc/{}/interfaces", enc(&node), vmid)) {
                    guest_net.insert(map::vm_ref(&kind, vmid), map::parse_lxc_ifaces(&v));
                }
            }
            if uv(g, "template") != 1 {
                if let Ok(l) = api.get(&format!("/nodes/{}/{}/{}/snapshot", enc(&node), kind, vmid)) {
                    snaps.insert(map::vm_ref(&kind, vmid), l);
                }
            }
        }
        slow.vm_configs = cfgs;
        slow.snapshots = snaps;
        slow.guest_net = guest_net;
        slow.agents = agents;
        slow.agent_info = agent_info;
        slow.extra = fetch_extra(api, &list);
    }

    let mut r = map::build(&map::Inputs {
        login_host,
        cluster_status: &cluster_status,
        resources: &resources,
        versions: &slow.versions,
        node_status: &slow.node_status,
        node_networks: &slow.node_networks,
        vm_configs: &slow.vm_configs,
        tasks: &tasks,
        snapshots: &slow.snapshots,
        guest_net: &slow.guest_net,
    });
    for vm in r.vms.iter_mut().filter(|v| v.power_state == crate::model::VmPowerState::Running) {
        vm.agent = slow.agents.get(&vm.opaque_ref).cloned().unwrap_or_default();
        vm.agent_distro = slow.agent_info.get(&vm.opaque_ref).map(|i| i.2.clone()).unwrap_or_default();
    }
    let _ = ctx.events.send(XenEvent::RecordsUpdated {
        pool: r.pool,
        hosts: r.hosts,
        vms: r.vms,
        srs: r.srs,
        networks: r.networks,
        pifs: r.pifs,
        vifs: r.vifs,
        vbds: r.vbds,
        vdis: r.vdis,
        pbds: r.pbds,
        tasks: r.tasks,
        snapshots: r.snapshots,
    });
    let mut extra = slow.extra.clone();
    extra.last_backup = last_backups(&tasks);
    let _ = ctx.events.send(XenEvent::PveExtra(Box::new(extra)));
    Ok(())
}

/// Last vzdump task per guest (tasks of jobs covering several guests carry no id).
pub fn last_backups(tasks: &Value) -> Vec<extra::BackupRun> {
    let mut out: Vec<extra::BackupRun> = Vec::new();
    for t in tasks.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        if sv(t, "type") != "vzdump" {
            continue;
        }
        let Ok(vmid) = sv(t, "id").parse::<u64>() else { continue };
        let run = extra::BackupRun {
            vmid,
            starttime: uv(t, "starttime"),
            running: t.get("endtime").map(|e| e.is_null()).unwrap_or(true),
            status: sv(t, "status"),
        };
        match out.iter_mut().find(|r| r.vmid == vmid) {
            Some(r) if r.starttime < run.starttime => *r = run,
            Some(_) => {}
            None => out.push(run),
        }
    }
    out
}

/// Backups, ISOs, container templates, backup jobs, HA, next VMID.
fn fetch_extra(api: &Api, resources: &[Value]) -> Extra {
    let mut x = Extra::default();
    let mut seen_shared = std::collections::HashSet::new();
    for st in resources.iter().filter(|e| sv(e, "type") == "storage" && sv(e, "status") == "available") {
        let (node, storage, content) = (sv(st, "node"), sv(st, "storage"), sv(st, "content"));
        if uv(st, "shared") == 1 && !seen_shared.insert(storage.clone()) {
            continue;
        }
        if !["backup", "iso", "vztmpl"].iter().any(|c| content.split(',').any(|x| x == *c)) {
            continue;
        }
        let Ok(vols) = api.get(&format!("/nodes/{}/storage/{}/content", enc(&node), enc(&storage))) else { continue };
        for v in vols.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            let vol = extra::Volume {
                volid: sv(v, "volid"),
                node: node.clone(),
                storage: storage.clone(),
                size: uv(v, "size"),
                ctime: uv(v, "ctime"),
                vmid: uv(v, "vmid"),
                notes: sv(v, "notes"),
                format: sv(v, "format"),
            };
            match sv(v, "content").as_str() {
                "backup" => x.backups.push(vol),
                "iso" => x.isos.push(vol),
                "vztmpl" => x.ct_templates.push(vol),
                _ => {}
            }
        }
    }
    for j in api.get("/cluster/backup").ok().and_then(|v| v.as_array().cloned()).unwrap_or_default() {
        let all = uv(&j, "all") == 1;
        x.jobs.push(extra::BackupJob {
            id: sv(&j, "id"),
            schedule: { let s = sv(&j, "schedule"); if s.is_empty() { format!("{} {}", sv(&j, "dow"), sv(&j, "starttime")) } else { s } },
            storage: sv(&j, "storage"),
            vmids: if all { "all".into() } else { sv(&j, "vmid") },
            enabled: j.get("enabled").map(|e| e.as_u64().unwrap_or(1) == 1 || e.as_bool().unwrap_or(false)).unwrap_or(true),
            mode: sv(&j, "mode"),
            comment: sv(&j, "comment"),
            all,
            compress: sv(&j, "compress"),
            prune: prop_str(&j, "prune-backups"),
        });
    }
    let ha_current = api.get("/cluster/ha/status/current").unwrap_or(Value::Null);
    let status: HashMap<String, String> = ha_current
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|e| sv(e, "type") == "service")
        .map(|e| (sv(e, "sid"), sv(e, "state")))
        .collect();
    x.ha_status = cluster::parse_ha_status(&ha_current);
    for r in api.get("/cluster/ha/resources").ok().and_then(|v| v.as_array().cloned()).unwrap_or_default() {
        let sid = sv(&r, "sid");
        let n = |k: &str| r.get(k).map(|_| admin::num(&r, k)).unwrap_or(1);
        x.ha.push(extra::HaResource {
            status: status.get(&sid).cloned().unwrap_or_default(),
            state: sv(&r, "state"),
            group: sv(&r, "group"),
            max_restart: n("max_restart"),
            max_relocate: n("max_relocate"),
            failback: r.get("failback").map(|_| admin::flag(&r, "failback")).unwrap_or(true),
            comment: sv(&r, "comment"),
            sid,
        });
    }
    x.ha_group_defs = api.get("/cluster/ha/groups").map(|v| cluster::parse_ha_groups(&v)).unwrap_or_default();
    x.ha_groups = x.ha_group_defs.iter().map(|g| g.id.clone()).collect();
    match api.get("/cluster/ha/rules") {
        Ok(v) => {
            x.ha_rules_api = true;
            x.ha_rules = cluster::parse_ha_rules(&v);
        }
        Err(_) => x.ha_rules_api = false,
    }
    x.next_vmid = api.get("/cluster/nextid").ok().map(|v| v.as_str().and_then(|s| s.parse().ok()).or(v.as_u64()).unwrap_or(0)).unwrap_or(0);
    x
}

/// `agent: 1` / `agent: enabled=1,fstrim_cloned_disks=1` in a VM configuration.
pub fn agent_enabled(cfg: &Value) -> bool {
    let a = sv(cfg, "agent");
    let first = a.split(',').next().unwrap_or("");
    first == "1" || a.split(',').any(|p| p == "enabled=1")
}

/// Proxmox endpoint of a power action (`None` when the guest type has none).
fn power_endpoint(kind: &str, action: &str) -> Option<&'static str> {
    Some(match (kind, action) {
        (_, "start") => "start",
        (_, "shutdown") => "shutdown",
        (_, "force_shutdown") => "stop",
        (_, "reboot") => "reboot",
        ("qemu", "force_reboot") => "reset",
        (_, "suspend") => "suspend",
        (_, "resume") => "resume",
        _ => return None,
    })
}

/// A guest as the ops need it.
struct Guest {
    kind: &'static str,
    vmid: u64,
    node: String,
    running: bool,
}

impl Guest {
    fn path(&self) -> String {
        format!("/nodes/{}/{}/{}", enc(&self.node), self.kind, self.vmid)
    }
}

/// `pve:vdi:pve:qemu:100:scsi0` / `pve:vbd:...` / `pve:vif:...` -> (vm ref, config key)
pub fn split_device_ref(r: &str) -> Option<(String, String)> {
    let rest = r.strip_prefix("pve:vdi:").or_else(|| r.strip_prefix("pve:vbd:")).or_else(|| r.strip_prefix("pve:vif:"))?;
    let (vref, key) = rest.rsplit_once(':')?;
    map::parse_vm_ref(vref)?;
    Some((vref.to_string(), key.to_string()))
}

/// First free `<prefix>N` key of a guest configuration.
pub fn free_key(cfg: &Value, prefix: &str, max: u32) -> Option<String> {
    (0..max).map(|i| format!("{}{}", prefix, i)).find(|k| cfg.get(k).is_none())
}

/// Set (or add) `key=value` in a Proxmox option string ("virtio=AA:..,bridge=vmbr0,firewall=1").
/// For a NIC model (`virtio`, `e1000`, ...) pass the model name as key.
pub fn set_opt(opts: &str, key: &str, value: &str) -> String {
    let mut parts: Vec<String> = opts.split(',').filter(|p| !p.is_empty()).map(String::from).collect();
    match parts.iter_mut().find(|p| p.split('=').next() == Some(key)) {
        Some(p) => *p = format!("{}={}", key, value),
        None => parts.push(format!("{}={}", key, value)),
    }
    parts.join(",")
}

/// `opts` without the `key=...` option.
pub fn del_opt(opts: &str, key: &str) -> String {
    opts.split(',').filter(|p| !p.is_empty() && p.split('=').next() != Some(key)).collect::<Vec<_>>().join(",")
}

const NIC_MODELS: [&str; 5] = ["virtio", "e1000", "e1000e", "rtl8139", "vmxnet3"];

fn valid_mac(mac: &str) -> bool {
    let p: Vec<&str> = mac.split(':').collect();
    p.len() == 6 && p.iter().all(|x| x.len() == 2 && x.chars().all(|c| c.is_ascii_hexdigit()))
}

const BACKUP_TIMEOUT: Duration = Duration::from_secs(6 * 3600);
/// The first file-restore call of a VM backup boots a helper VM on the node.
const FILE_RESTORE_TIMEOUT: Duration = Duration::from_secs(180);

impl Ctx {
    fn guest(&self, vm_ref: &str) -> Result<Guest, String> {
        let (kind, vmid) = map::parse_vm_ref(vm_ref).ok_or("not a Proxmox guest")?;
        let (node, running) = self.placement.lock().unwrap_or_else(|e| e.into_inner()).get(vm_ref).cloned().ok_or("guest not found in the cluster")?;
        Ok(Guest { kind: if kind == "lxc" { "lxc" } else { "qemu" }, vmid, node, running })
    }

    /// POST/DELETE answering a UPID: wait for the task.
    fn task(&self, node: &str, answer: Value, timeout: Duration) -> Result<(), String> {
        match answer.as_str() {
            Some(u) if u.starts_with("UPID:") => self.api.wait_task(node, u, timeout),
            _ => Ok(()),
        }
    }

    fn config(&self, g: &Guest) -> Result<Value, String> {
        self.api.get(&format!("{}/config", g.path()))
    }

    fn set_config(&self, g: &Guest, params: &[(&str, &str)]) -> Result<(), String> {
        // POST = asynchronous update (returns a UPID for long ones, e.g. disk allocation)
        let a = self.api.post(&format!("{}/config", g.path()), params)?;
        self.task(&g.node, a, TASK_TIMEOUT)
    }

    /// Report how far a power command got on one guest.
    fn power(&self, vm_ref: &str, action: &str, stage: PowerStage) {
        let _ = self.events.send(XenEvent::PowerProgress { vm_ref: vm_ref.to_string(), action: action.to_string(), stage });
    }

    fn power_end(&self, vm_ref: &str, action: &str, r: &Result<String, String>) {
        self.power(vm_ref, action, match r {
            Ok(_) => PowerStage::Done,
            Err(e) => PowerStage::Failed(e.clone()),
        });
    }

    fn done(&self, name: String, r: Result<String, String>) {
        let (success, message) = match r {
            Ok(extra) if extra.is_empty() => (true, format!("{} completed", name)),
            Ok(extra) => (true, format!("{} completed: {}", name, extra)),
            Err(e) => (false, format!("{} failed: {}", name, e)),
        };
        self.dirty.store(true, Ordering::Relaxed);
        let _ = self.events.send(XenEvent::TaskCompleted { task_name: name, success, message });
    }

    /// Proxmox Backup Server storage: it compresses (and deduplicates) by itself.
    fn is_pbs(&self, storage: &str) -> bool {
        self.api.get(&format!("/storage/{}", enc(storage))).map(|v| sv(&v, "type") == "pbs").unwrap_or(false)
    }

    fn next_vmid(&self) -> Result<u64, String> {
        let v = self.api.get("/cluster/nextid")?;
        v.as_str().and_then(|s| s.parse().ok()).or(v.as_u64()).ok_or_else(|| "no free VMID".into())
    }
}

fn handle_op(ctx: &Ctx, cmd: XenCommand) {
    let api = &ctx.api;
    let ok = |_: ()| String::new();
    match cmd {
        XenCommand::VmPower { vm_ref, action } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let ep = power_endpoint(g.kind, &action).ok_or_else(|| format!("'{}' is not available for {} guests", action, g.kind))?;
                let a = api.post(&format!("{}/status/{}", g.path(), ep), &[])?;
                ctx.power(&vm_ref, &action, PowerStage::Accepted);
                ctx.task(&g.node, a, TASK_TIMEOUT).map(ok)
            });
            ctx.power_end(&vm_ref, &action, &r);
            ctx.done(format!("{} {}", action, vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::VmPowerMany { vm_refs, action } => {
            // Proxmox answers each request with a task id at once: start all, then wait
            let mut started = Vec::new();
            for vm_ref in &vm_refs {
                let r = ctx.guest(vm_ref).and_then(|g| {
                    let ep = power_endpoint(g.kind, &action).ok_or_else(|| format!("'{}' is not available for {} guests", action, g.kind))?;
                    let a = api.post(&format!("{}/status/{}", g.path(), ep), &[])?;
                    Ok((g.node.clone(), a))
                });
                match r {
                    Ok(t) => {
                        ctx.power(vm_ref, &action, PowerStage::Accepted);
                        started.push((vm_ref.clone(), t))
                    }
                    Err(e) => {
                        ctx.power(vm_ref, &action, PowerStage::Failed(e.clone()));
                        ctx.done(format!("{} {}", action, vm_ref.trim_start_matches("pve:")), Err(e))
                    }
                }
            }
            for (vm_ref, (node, answer)) in started {
                let r = ctx.task(&node, answer, TASK_TIMEOUT).map(ok);
                ctx.power_end(&vm_ref, &action, &r);
                ctx.done(format!("{} {}", action, vm_ref.trim_start_matches("pve:")), r);
            }
        }
        XenCommand::HostReboot { host_ref } => {
            let node = map::parse_host_ref(&host_ref).unwrap_or_default().to_string();
            let r = api.post(&format!("/nodes/{}/status", enc(&node)), &[("command", "reboot")]).map(|_| String::new());
            ctx.done(format!("Reboot of node {}", node), r);
        }
        XenCommand::HostShutdown { host_ref } => {
            let node = map::parse_host_ref(&host_ref).unwrap_or_default().to_string();
            let r = api.post(&format!("/nodes/{}/status", enc(&node)), &[("command", "shutdown")]).map(|_| String::new());
            ctx.done(format!("Shutdown of node {}", node), r);
        }

        // ---- Snapshots
        XenCommand::VmSnapshot { vm_ref, name } => snapshot(ctx, &vm_ref, &name, false),
        XenCommand::VmCheckpoint { vm_ref, name } => snapshot(ctx, &vm_ref, &name, true),
        XenCommand::VmRevertSnapshot { snapshot_ref } => {
            let r = (|| {
                let (vref, name) = map::parse_snap_ref(&snapshot_ref).ok_or("not a Proxmox snapshot")?;
                let g = ctx.guest(&vref)?;
                let a = api.post(&format!("{}/snapshot/{}/rollback", g.path(), enc(&name)), &[])?;
                ctx.task(&g.node, a, TASK_TIMEOUT).map(ok)
            })();
            ctx.done(format!("Revert to {}", snapshot_ref.trim_start_matches("pve:snap:")), r);
        }
        XenCommand::VmDeleteSnapshot { snapshot_ref } => {
            let r = (|| {
                let (vref, name) = map::parse_snap_ref(&snapshot_ref).ok_or("not a Proxmox snapshot")?;
                let g = ctx.guest(&vref)?;
                let a = api.delete(&format!("{}/snapshot/{}", g.path(), enc(&name)))?;
                ctx.task(&g.node, a, TASK_TIMEOUT).map(ok)
            })();
            ctx.done(format!("Delete snapshot {}", snapshot_ref.trim_start_matches("pve:snap:")), r);
        }

        // ---- Migration between nodes
        XenCommand::VmPoolMigrate { vm_ref, host_ref } => {
            let target = map::parse_host_ref(&host_ref).unwrap_or_default().to_string();
            let r = ctx.guest(&vm_ref).and_then(|g| {
                if g.node == target {
                    return Err(format!("already on {}", target));
                }
                let mut p: Vec<(&str, &str)> = vec![("target", target.as_str())];
                if g.kind == "qemu" {
                    p.push(("with-local-disks", "1"));
                    if g.running {
                        p.push(("online", "1"));
                    }
                } else if g.running {
                    // containers cannot live-migrate: restart migration
                    p.push(("restart", "1"));
                }
                let a = api.post(&format!("{}/migrate", g.path()), &p)?;
                ctx.task(&g.node, a, BACKUP_TIMEOUT).map(ok)
            });
            ctx.done(format!("Migration of {} to {}", vm_ref.trim_start_matches("pve:"), target), r);
        }

        // ---- Memory, CPU, name
        XenCommand::VmSetMemory { vm_ref, min_bytes, max_bytes } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let max = (max_bytes / (1024 * 1024)).max(16).to_string();
                let min = (min_bytes / (1024 * 1024)).to_string();
                let mut p: Vec<(&str, &str)> = vec![("memory", max.as_str())];
                if g.kind == "qemu" {
                    // balloon = minimum; equal to maximum = no ballooning target below max
                    p.push(("balloon", if min_bytes > 0 && min_bytes < max_bytes { min.as_str() } else { max.as_str() }));
                }
                ctx.set_config(&g, &p).map(ok)
            });
            ctx.done(format!("Memory of {}", vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::VmUpdateProperties { vm_ref, name, description, vcpus, host_affinity: _ } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let cores = new_cores(&ctx.config(&g)?, vcpus)?.map(|c| c.to_string());
                let name_key = if g.kind == "lxc" { "hostname" } else { "name" };
                let mut params = vec![(name_key, name.as_str()), ("description", description.as_str())];
                params.extend(cores.as_deref().map(|c| ("cores", c)));
                ctx.set_config(&g, &params).map(ok)
            });
            ctx.done(format!("Properties of {}", vm_ref.trim_start_matches("pve:")), r);
        }

        // ---- Disks
        XenCommand::PveAddDisk { vm_ref, sr_ref, size_gb } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let (_, storage) = map::parse_sr_ref(&sr_ref).ok_or("choose a Proxmox storage")?;
                let cfg = ctx.config(&g)?;
                let (key, value) = if g.kind == "lxc" {
                    let k = free_key(&cfg, "mp", 256).ok_or("no free mount point slot")?;
                    let v = format!("{}:{},mp=/mnt/{}", storage, size_gb.max(1), k);
                    (k, v)
                } else {
                    let k = free_key(&cfg, "scsi", 31).ok_or("no free SCSI slot")?;
                    (k, format!("{}:{}", storage, size_gb.max(1)))
                };
                ctx.set_config(&g, &[(key.as_str(), value.as_str())]).map(|_| format!("{} ({} GB on {})", key, size_gb, storage))
            });
            ctx.done(format!("New disk for {}", vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::VdiResize { vdi_ref, new_size_bytes } => {
            let r = (|| {
                let (vref, key) = split_device_ref(&vdi_ref).ok_or("not a Proxmox disk")?;
                let g = ctx.guest(&vref)?;
                let gb = format!("{}G", new_size_bytes.div_ceil(1 << 30));
                let a = api.put(&format!("{}/resize", g.path()), &[("disk", key.as_str()), ("size", gb.as_str())])?;
                ctx.task(&g.node, a, TASK_TIMEOUT).map(|_| format!("{} -> {}", key, gb))
            })();
            ctx.done("Disk resize".into(), r);
        }
        XenCommand::VbdDestroy { vbd_ref } => {
            let r = (|| {
                let (vref, key) = split_device_ref(&vbd_ref).ok_or("not a Proxmox disk")?;
                if key == "rootfs" {
                    return Err("the root filesystem of a container cannot be detached".to_string());
                }
                let g = ctx.guest(&vref)?;
                ctx.set_config(&g, &[("delete", key.as_str())])?;
                Ok(if g.kind == "qemu" { format!("{} detached (kept as an unused disk)", key) } else { format!("{} removed", key) })
            })();
            ctx.done("Detach disk".into(), r);
        }
        XenCommand::VbdEject { vbd_ref } => {
            let r = (|| {
                let (vref, key) = split_device_ref(&vbd_ref).ok_or("not a Proxmox drive")?;
                let g = ctx.guest(&vref)?;
                ctx.set_config(&g, &[(key.as_str(), "none,media=cdrom")]).map(ok)
            })();
            ctx.done("Eject CD".into(), r);
        }

        // ---- NICs
        XenCommand::VifCreate { vm_ref, network_ref, mac, mtu, vlan } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let bridge = network_ref.strip_prefix("pve:net:").ok_or("choose a Proxmox bridge")?.to_string();
                let cfg = ctx.config(&g)?;
                let key = free_key(&cfg, "net", 32).ok_or("no free NIC slot")?;
                let mac = mac.trim().to_ascii_uppercase();
                let mut value = if g.kind == "lxc" {
                    let mut v = format!("name=eth{},bridge={},ip=dhcp", key.trim_start_matches("net"), bridge);
                    if valid_mac(&mac) {
                        v.push_str(&format!(",hwaddr={}", mac));
                    }
                    v
                } else if valid_mac(&mac) {
                    format!("virtio={},bridge={}", mac, bridge)
                } else {
                    format!("virtio,bridge={}", bridge)
                };
                if mtu > 0 && mtu != 1500 {
                    value.push_str(&format!(",mtu={}", mtu));
                }
                if vlan > 0 {
                    value.push_str(&format!(",tag={}", vlan));
                }
                ctx.set_config(&g, &[(key.as_str(), value.as_str())]).map(|_| format!("{} on {}", key, bridge))
            });
            ctx.done(format!("New NIC for {}", vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::VifUpdate { vif_ref, network_ref, mac, mtu, qos_rate: _, vlan } => {
            let r = edit_nic(ctx, &vif_ref, |kind, mut v| {
                if let Some(br) = network_ref.strip_prefix("pve:net:") {
                    v = set_opt(&v, "bridge", br);
                }
                let mac = mac.trim().to_ascii_uppercase();
                if valid_mac(&mac) {
                    if kind == "lxc" {
                        v = set_opt(&v, "hwaddr", &mac);
                    } else if let Some(model) = NIC_MODELS.iter().find(|m| v.split(',').any(|p| p.split('=').next() == Some(**m))) {
                        v = set_opt(&v, model, &mac);
                    }
                }
                if mtu > 0 {
                    v = set_opt(&v, "mtu", &mtu.to_string());
                }
                if vlan > 0 {
                    v = set_opt(&v, "tag", &vlan.to_string());
                } else {
                    v = del_opt(&v, "tag");
                }
                v
            });
            ctx.done("NIC update".into(), r);
        }
        XenCommand::VifPlug { vif_ref } => {
            let r = edit_nic(ctx, &vif_ref, |_, v| set_opt(&v, "link_down", "0"));
            ctx.done("Connect NIC".into(), r);
        }
        XenCommand::VifUnplug { vif_ref } => {
            let r = edit_nic(ctx, &vif_ref, |_, v| set_opt(&v, "link_down", "1"));
            ctx.done("Disconnect NIC".into(), r);
        }
        XenCommand::VifDestroy { vif_ref } => {
            let r = (|| {
                let (vref, key) = split_device_ref(&vif_ref).ok_or("not a Proxmox NIC")?;
                let g = ctx.guest(&vref)?;
                ctx.set_config(&g, &[("delete", key.as_str())]).map(|_| format!("{} removed", key))
            })();
            ctx.done("Remove NIC".into(), r);
        }

        // ---- New guest
        XenCommand::PveCreate(spec) => {
            let what = if spec.container { "container" } else { "VM" };
            let r = create_guest(ctx, &spec);
            ctx.done(format!("New {} {}", what, spec.name), r);
        }

        // ---- Backups
        XenCommand::PveBackupRun { vm_ref, storage } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let vmid = g.vmid.to_string();
                let mut p: Vec<(&str, &str)> = vec![("vmid", vmid.as_str()), ("storage", storage.as_str()), ("mode", "snapshot")];
                if !ctx.is_pbs(&storage) {
                    p.push(("compress", "zstd"));
                }
                let a = api.post(&format!("/nodes/{}/vzdump", enc(&g.node)), &p)?;
                ctx.task(&g.node, a, BACKUP_TIMEOUT).map(|_| format!("saved on {}", storage))
            });
            ctx.done(format!("Backup of {}", vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::PveRestore { volid, node, storage, kind } => {
            let r = (|| {
                let vmid = ctx.next_vmid()?.to_string();
                let a = if kind == "lxc" {
                    api.post(
                        &format!("/nodes/{}/lxc", enc(&node)),
                        &[("vmid", vmid.as_str()), ("ostemplate", volid.as_str()), ("restore", "1"), ("storage", storage.as_str()), ("unique", "1")],
                    )?
                } else {
                    api.post(
                        &format!("/nodes/{}/qemu", enc(&node)),
                        &[("vmid", vmid.as_str()), ("archive", volid.as_str()), ("storage", storage.as_str()), ("unique", "1")],
                    )?
                };
                ctx.task(&node, a, BACKUP_TIMEOUT).map(|_| format!("restored as new guest {} (new MAC addresses, not started)", vmid))
            })();
            ctx.done(format!("Restore of {}", volid), r);
        }

        // ---- Backup jobs (schedule + retention)
        XenCommand::PveBackupJobSave(spec) => {
            let r = (|| {
                if spec.schedule.trim().is_empty() || spec.storage.is_empty() {
                    return Err("schedule and storage are required".to_string());
                }
                if !spec.all && spec.vmids.is_empty() {
                    return Err("select at least one guest, or all guests".to_string());
                }
                let (mut params, mut delete) = spec.params();
                if ctx.is_pbs(&spec.storage) {
                    // PBS compresses by itself: no compression option on the job
                    params.retain(|(k, _)| k != "compress");
                    delete.push("compress".into());
                }
                let mut p: Vec<(&str, &str)> = params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                match &spec.id {
                    Some(id) => {
                        let del = delete.join(",");
                        if !del.is_empty() {
                            p.push(("delete", del.as_str()));
                        }
                        api.put(&format!("/cluster/backup/{}", enc(id)), &p).map(|_| format!("job {} updated", id))
                    }
                    None => api.post("/cluster/backup", &p).map(|_| "job created".to_string()),
                }
            })();
            ctx.done("Backup job".into(), r);
        }
        XenCommand::PveBackupJobDelete { id } => {
            let r = api.delete(&format!("/cluster/backup/{}", enc(&id))).map(|_| format!("job {} deleted", id));
            ctx.done("Backup job".into(), r);
        }

        // ---- File-level restore from Proxmox Backup Server
        XenCommand::PveFileList { node, storage, volid, filepath } => {
            let path = format!(
                "/nodes/{}/storage/{}/file-restore/list?volume={}&filepath={}",
                enc(&node),
                enc(&storage),
                enc(&volid),
                enc(&filepath)
            );
            let entries = api.get_slow(&path, FILE_RESTORE_TIMEOUT).map(|v| extra::parse_file_list(&v));
            let _ = ctx.events.send(XenEvent::PveFiles { volid, filepath, entries });
        }
        XenCommand::PveFileDownload { node, storage, volid, filepath, name, is_dir, dest_dir } => {
            let r = (|| {
                let clean: String = name.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '\0')).collect();
                let clean = if clean.trim().is_empty() || clean == "." || clean == ".." { "restore".to_string() } else { clean };
                std::fs::create_dir_all(&dest_dir).map_err(|e| format!("cannot create {:?}: {}", dest_dir, e))?;
                let target = dest_dir.join(if is_dir { format!("{}.zip", clean) } else { clean });
                let path = format!(
                    "/nodes/{}/storage/{}/file-restore/download?volume={}&filepath={}&tar=0",
                    enc(&node),
                    enc(&storage),
                    enc(&volid),
                    enc(&filepath)
                );
                let n = api.download(&path, &target, FILE_RESTORE_TIMEOUT)?;
                Ok(format!("saved {} ({} KB)", target.display(), n / 1024))
            })();
            ctx.done(format!("Restore of {}", name), r);
        }

        XenCommand::RrdFetch { key, uuid, is_host, start, interval, .. } => {
            let points = (|| {
                let path = if is_host {
                    let node = uuid.strip_prefix("pve-node-").ok_or("not a Proxmox node")?;
                    format!("/nodes/{}", enc(node))
                } else {
                    // uuid "pve-qemu-100" -> ref "pve:qemu:100"
                    let vref = uuid.strip_prefix("pve-").map(|r| format!("pve:{}", r.replacen('-', ":", 1))).ok_or("not a Proxmox guest")?;
                    ctx.guest(&vref)?.path()
                };
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let tf = rrd::timeframe_for(now.saturating_sub(start));
                let data = api.get(&format!("{}/rrddata?timeframe={}&cf=AVERAGE", path, tf))?;
                Ok::<_, String>(rrd::parse_rrddata(&data, is_host, start))
            })();
            let _ = ctx.events.send(XenEvent::RrdData { key, interval, points });
        }
        // ---- Delete, clone, template
        XenCommand::VmDestroy { vm_ref } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                if g.running {
                    return Err("shut the guest down first".to_string());
                }
                run_call(ctx, &admin::delete_guest(&g.node, g.kind, g.vmid)).map(|_| "guest and its disks deleted".to_string())
            });
            ctx.done(format!("Delete {}", vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::VmClone { vm_ref, new_name } => {
            let r = ctx.guest(&vm_ref).and_then(|g| {
                let newid = ctx.next_vmid()?;
                let spec = admin::CloneSpec { node: g.node.clone(), kind: g.kind.into(), vmid: g.vmid, newid, name: new_name.clone(), full: true, ..Default::default() };
                run_call(ctx, &admin::clone(&spec)?).map(|_| format!("new guest {}", newid))
            });
            ctx.done(format!("Clone of {}", vm_ref.trim_start_matches("pve:")), r);
        }
        XenCommand::VmCloneSnapshot { snapshot_ref, new_name } => {
            let r = (|| {
                let (vref, snap) = map::parse_snap_ref(&snapshot_ref).ok_or("not a Proxmox snapshot")?;
                let g = ctx.guest(&vref)?;
                let newid = ctx.next_vmid()?;
                let name: String = new_name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '-' }).collect();
                let spec = admin::CloneSpec {
                    node: g.node.clone(),
                    kind: g.kind.into(),
                    vmid: g.vmid,
                    newid,
                    name: name.trim_matches('-').to_string(),
                    full: true,
                    snapname: snap,
                    ..Default::default()
                };
                run_call(ctx, &admin::clone(&spec)?).map(|_| format!("new guest {}", newid))
            })();
            ctx.done("New guest from snapshot".into(), r);
        }
        XenCommand::TaskCancel { task_ref } => {
            let r = admin::task_cancel(&task_ref).and_then(|c| run_call(ctx, &c)).map(|_| String::new());
            ctx.done("Cancel task".into(), r);
        }

        XenCommand::PveUpload { node, storage, content, file } => {
            let r = (|| {
                let name = file.file_name().and_then(|n| n.to_str()).ok_or("invalid file name")?.to_string();
                admin::check_media_name(&name, &content)?;
                let a = api.upload(&format!("/nodes/{}/storage/{}/upload", enc(&node), enc(&storage)), &[("content", content.as_str())], &file, &name)?;
                if let Some(u) = a.as_str().filter(|u| u.starts_with("UPID:")) {
                    api.wait_task(&node, u, Duration::from_secs(3600))?;
                }
                Ok(format!("{} uploaded to {}", name, storage))
            })();
            ctx.done("Upload".into(), r);
            let q = node::q_content(&node, &storage);
            let data = api.get(&q.path);
            let _ = ctx.events.send(XenEvent::PveData { key: q.key, data });
        }

        // ---- Administration windows
        XenCommand::PveQuery(q) => {
            let data = api.get(&q.path);
            let _ = ctx.events.send(XenEvent::PveData { key: q.key, data });
        }
        XenCommand::PveCall(call) => {
            let r = run_call(ctx, &call);
            if let Some(key) = &call.reply {
                let _ = ctx.events.send(XenEvent::PveData { key: key.clone(), data: r.clone() });
            }
            ctx.done(call.label.clone(), r.map(|_| String::new()));
            for q in call.requery {
                let data = api.get(&q.path);
                let _ = ctx.events.send(XenEvent::PveData { key: q.key, data });
            }
        }

        XenCommand::HaComputeMax { seq, .. } => {
            let _ = ctx.events.send(XenEvent::HaMaxFailures(seq, Err("XCP-ng HA is not available on Proxmox (use Pool > Proxmox HA)".into())));
        }
        other => {
            let _ = ctx.events.send(XenEvent::Error(format!("Not available on Proxmox yet: {}", command_name(&other))));
        }
    }
}

/// Send an administration call; wait for its task when the answer is a UPID.
/// Returns the answer of the call (the UPID for tasks).
fn run_call(ctx: &Ctx, c: &admin::Call) -> Result<Value, String> {
    let p: Vec<(&str, &str)> = c.params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let a = match c.method {
        admin::Method::Post => ctx.api.post(&c.path, &p)?,
        admin::Method::Put => ctx.api.put(&c.path, &p)?,
        admin::Method::Delete => ctx.api.delete(&c.path)?,
    };
    match a.as_str() {
        Some(u) if u.starts_with("UPID:") => {
            let node = admin::upid_node(u).ok_or("malformed task id")?;
            ctx.api.wait_task(node, u, Duration::from_secs(c.timeout_secs))?;
        }
        _ => {}
    }
    Ok(a)
}

fn snapshot(ctx: &Ctx, vm_ref: &str, label: &str, with_memory: bool) {
    let r = ctx.guest(vm_ref).and_then(|g| {
        let name = map::snapshot_name(label);
        let mut p: Vec<(&str, &str)> = vec![("snapname", name.as_str()), ("description", label)];
        if with_memory && g.kind == "qemu" && g.running {
            p.push(("vmstate", "1"));
        }
        let a = ctx.api.post(&format!("{}/snapshot", g.path()), &p)?;
        ctx.task(&g.node, a, TASK_TIMEOUT).map(|_| name.clone())
    });
    ctx.done(format!("Snapshot of {}", vm_ref.trim_start_matches("pve:")), r);
}

/// Change one NIC option string (`netN`) of a guest.
fn edit_nic(ctx: &Ctx, vif_ref: &str, f: impl FnOnce(&str, String) -> String) -> Result<String, String> {
    let (vref, key) = split_device_ref(vif_ref).ok_or("not a Proxmox NIC")?;
    let g = ctx.guest(&vref)?;
    let cfg = ctx.config(&g)?;
    let cur = cfg.get(&key).and_then(|v| v.as_str()).ok_or_else(|| format!("{} not found", key))?.to_string();
    let new = f(g.kind, cur);
    ctx.set_config(&g, &[(key.as_str(), new.as_str())]).map(|_| key)
}

fn create_guest(ctx: &Ctx, s: &CreateSpec) -> Result<String, String> {
    if s.node.is_empty() || s.storage.is_empty() {
        return Err("node and storage are required".into());
    }
    let vmid = if s.vmid > 0 { s.vmid } else { ctx.next_vmid()? }.to_string();
    let cores = s.cores.max(1).to_string();
    let memory = s.memory_mb.max(64).to_string();
    let disk = format!("{}:{}", s.storage, s.disk_gb.max(1));
    let start = if s.start { "1" } else { "0" };
    let a = if s.container {
        if s.media.is_empty() {
            return Err("choose a container template".into());
        }
        let net = format!("name=eth0,bridge={},ip=dhcp", s.bridge);
        let mut p: Vec<(&str, &str)> = vec![
            ("vmid", &vmid),
            ("hostname", &s.name),
            ("cores", &cores),
            ("memory", &memory),
            ("ostemplate", &s.media),
            ("rootfs", &disk),
            ("unprivileged", "1"),
            ("start", start),
        ];
        if !s.bridge.is_empty() {
            p.push(("net0", &net));
        }
        if !s.password.is_empty() {
            p.push(("password", &s.password));
        }
        ctx.api.post(&format!("/nodes/{}/lxc", enc(&s.node)), &p)?
    } else {
        let net = format!("virtio,bridge={}", s.bridge);
        let cd = format!("{},media=cdrom", s.media);
        let ostype = if s.ostype.is_empty() { "l26" } else { s.ostype.as_str() };
        let mut p: Vec<(&str, &str)> = vec![
            ("vmid", &vmid),
            ("name", &s.name),
            ("cores", &cores),
            ("memory", &memory),
            ("ostype", ostype),
            ("scsihw", "virtio-scsi-single"),
            ("scsi0", &disk),
            ("boot", "order=scsi0;ide2;net0"),
            ("start", start),
        ];
        if !s.bridge.is_empty() {
            p.push(("net0", &net));
        }
        if !s.media.is_empty() {
            p.push(("ide2", &cd));
        }
        ctx.api.post(&format!("/nodes/{}/qemu", enc(&s.node)), &p)?
    };
    ctx.task(&s.node, a, TASK_TIMEOUT).map(|_| format!("VMID {}", vmid))
}

/// Sample Proxmox-only data for `--demo-pve`.
#[cfg(test)]
pub fn demo_extra() -> Extra {
    use extra::{BackupJob, BackupRun, HaResource, Volume};
    let vol = |volid: &str, storage: &str, vmid: u64, ctime: u64, size: u64| Volume {
        volid: volid.into(),
        node: "pve1".into(),
        storage: storage.into(),
        size,
        ctime,
        vmid,
        notes: String::new(),
        format: String::new(),
    };
    Extra {
        backups: vec![
            vol("nfs-iso:backup/vzdump-qemu-101-2025_11_24-01_00_02.vma.zst", "nfs-iso", 101, 1763946002, 48_000_000_000),
            vol("pbs-main:backup/vm/101/2025-11-25T01:00:03Z", "pbs-main", 101, 1764032403, 48_600_000_000),
            vol("nfs-iso:backup/vzdump-lxc-200-2025_11_25-01_20_00.tar.zst", "nfs-iso", 200, 1764033600, 410_000_000),
        ],
        isos: vec![vol("nfs-iso:iso/debian-12.7.0-amd64-netinst.iso", "nfs-iso", 0, 0, 660_000_000), vol("nfs-iso:iso/virtio-win.iso", "nfs-iso", 0, 0, 700_000_000)],
        ct_templates: vec![vol("nfs-iso:vztmpl/debian-12-standard_12.7-1_amd64.tar.zst", "nfs-iso", 0, 0, 120_000_000)],
        jobs: vec![BackupJob {
            id: "backup-nightly".into(),
            schedule: "01:00".into(),
            storage: "nfs-iso".into(),
            vmids: "100,101,200".into(),
            enabled: true,
            mode: "snapshot".into(),
            comment: "nightly".into(),
            all: false,
            compress: "zstd".into(),
            prune: "keep-daily=7,keep-weekly=4,keep-monthly=3".into(),
        }],
        ha: vec![HaResource {
            sid: "vm:100".into(),
            state: "started".into(),
            group: String::new(),
            status: "started".into(),
            max_restart: 1,
            max_relocate: 1,
            failback: true,
            comment: String::new(),
        }],
        ha_groups: vec!["prefer-pve1".into()],
        ha_group_defs: Vec::new(),
        ha_rules: Vec::new(),
        ha_rules_api: false,
        ha_status: Vec::new(),
        last_backup: vec![
            BackupRun { vmid: 101, starttime: 1764032403, running: false, status: "OK".into() },
            BackupRun { vmid: 200, starttime: 1764033600, running: false, status: "job errors".into() },
        ],
        next_vmid: 103,
    }
}

/// Short name of a command for error messages.
fn command_name(cmd: &XenCommand) -> String {
    let dbg = format!("{:?}", cmd);
    dbg.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("operation").to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn nic_vlan_tag_options() {
        assert_eq!(super::set_opt("virtio=AA:BB:CC:DD:EE:FF,bridge=vmbr1", "tag", "20"), "virtio=AA:BB:CC:DD:EE:FF,bridge=vmbr1,tag=20");
        assert_eq!(super::del_opt("virtio=AA,bridge=vmbr1,tag=20,firewall=1", "tag"), "virtio=AA,bridge=vmbr1,firewall=1");
        assert_eq!(super::del_opt("virtio=AA,bridge=vmbr1", "tag"), "virtio=AA,bridge=vmbr1");
    }

    use super::*;

    #[test]
    fn prune_backups_as_object_or_text() {
        let obj = serde_json::json!({"prune-backups": {"keep-daily": 7, "keep-weekly": "4", "keep-all": false}});
        let r = extra::Retention::parse(&prop_str(&obj, "prune-backups"));
        assert_eq!((r.daily, r.weekly, r.keep_all), (Some(7), Some(4), false));
        let txt = serde_json::json!({"prune-backups": "keep-last=3"});
        assert_eq!(extra::Retention::parse(&prop_str(&txt, "prune-backups")).last, Some(3));
        assert_eq!(prop_str(&serde_json::json!({}), "prune-backups"), "");
    }

    #[test]
    fn power_map() {
        assert_eq!(power_endpoint("qemu", "force_reboot"), Some("reset"));
        assert_eq!(power_endpoint("lxc", "force_reboot"), None);
        assert_eq!(power_endpoint("lxc", "force_shutdown"), Some("stop"));
        assert_eq!(power_endpoint("qemu", "shutdown"), Some("shutdown"));
    }

    #[test]
    fn console_paths() {
        assert_eq!(console_path("pve:qemu:100", "pve:node:pve1").as_deref(), Some("/nodes/pve1/qemu/100"));
        assert_eq!(console_path("pve:lxc:200", "pve:node:pve 2").as_deref(), Some("/nodes/pve%202/lxc/200"));
        assert_eq!(console_path("pve:shell:pve1", "").as_deref(), Some("/nodes/pve1"));
        request_upgrade_shell("pve9");
        assert_eq!(console_path("pve:shell:pve9", "").as_deref(), Some("/nodes/pve9#upgrade"));
        assert_eq!(console_path("pve:shell:pve9", "").as_deref(), Some("/nodes/pve9"));
        assert_eq!(console_path("OpaqueRef:x", "OpaqueRef:h"), None);
    }

    #[test]
    fn guest_uuid_to_ref() {
        let uuid = "pve-qemu-100";
        let vref = uuid.strip_prefix("pve-").map(|r| r.replacen('-', ":", 1)).map(|r| format!("pve:{}", r)).unwrap();
        assert_eq!(vref, "pve:qemu:100");
        assert_eq!(map::parse_vm_ref(&vref), Some(("qemu", 100)));
    }

    #[test]
    fn device_refs_and_options() {
        assert_eq!(split_device_ref("pve:vdi:pve:qemu:100:scsi0"), Some(("pve:qemu:100".into(), "scsi0".into())));
        assert_eq!(split_device_ref("pve:vif:pve:lxc:200:net1"), Some(("pve:lxc:200".into(), "net1".into())));
        assert_eq!(split_device_ref("OpaqueRef:x"), None);
        let cfg = serde_json::json!({"scsi0": "x", "scsi1": "y", "net0": "z"});
        assert_eq!(free_key(&cfg, "scsi", 31).as_deref(), Some("scsi2"));
        assert_eq!(free_key(&cfg, "net", 32).as_deref(), Some("net1"));
        assert_eq!(set_opt("virtio=AA:BB:CC:DD:EE:FF,bridge=vmbr0,firewall=1", "bridge", "vmbr1"), "virtio=AA:BB:CC:DD:EE:FF,bridge=vmbr1,firewall=1");
        assert_eq!(set_opt("virtio,bridge=vmbr0", "link_down", "1"), "virtio,bridge=vmbr0,link_down=1");
        assert!(valid_mac("BC:24:11:00:00:01"));
        assert!(!valid_mac("auto"));
    }

    #[test]
    fn last_backup_per_guest() {
        let t = serde_json::json!([
            {"type":"vzdump","id":"101","starttime":10,"endtime":20,"status":"OK"},
            {"type":"vzdump","id":"101","starttime":30},
            {"type":"vzdump","id":"","starttime":40,"endtime":50,"status":"OK"},
            {"type":"qmstart","id":"101","starttime":60,"endtime":61,"status":"OK"}
        ]);
        let r = last_backups(&t);
        assert_eq!(r.len(), 1);
        assert!(r[0].running);
        assert_eq!(r[0].starttime, 30);
    }

    #[test]
    fn retention_round_trip() {
        use extra::{JobSpec, Retention};
        let r = Retention::parse("keep-daily=7, keep-last=3,keep-weekly=4");
        assert_eq!((r.last, r.daily, r.weekly, r.monthly), (Some(3), Some(7), Some(4), None));
        assert_eq!(r.format(), "keep-last=3,keep-daily=7,keep-weekly=4");
        assert_eq!(Retention::parse("keep-all=1").format(), "keep-all=1");
        assert_eq!(Retention::default().format(), "");
        assert_eq!(Retention::default().describe(), "storage default");
        let spec = JobSpec {
            id: Some("backup-1".into()),
            enabled: true,
            schedule: "mon..fri 01:00".into(),
            storage: "nfs".into(),
            all: false,
            vmids: vec![100, 101],
            mode: "snapshot".into(),
            compress: "zstd".into(),
            retention: Retention::default(),
            comment: String::new(),
        };
        let (p, del) = spec.params();
        assert!(p.contains(&("vmid".into(), "100,101".into())));
        assert!(del.contains(&"prune-backups".to_string()) && del.contains(&"comment".to_string()));
        let all = JobSpec { all: true, retention: Retention { daily: Some(7), ..Default::default() }, ..spec };
        let (p, del) = all.params();
        assert!(p.contains(&("all".into(), "1".into())) && p.contains(&("prune-backups".into(), "keep-daily=7".into())));
        assert_eq!(del, vec!["vmid".to_string(), "comment".to_string()]);
    }

    #[test]
    fn agent_flag() {
        assert!(agent_enabled(&serde_json::json!({"agent": "1"})));
        assert!(agent_enabled(&serde_json::json!({"agent": "enabled=1,fstrim_cloned_disks=1"})));
        assert!(agent_enabled(&serde_json::json!({"agent": 1})));
        assert!(!agent_enabled(&serde_json::json!({"agent": "0"})));
        assert!(!agent_enabled(&serde_json::json!({})));
    }

    #[test]
    fn names() {
        assert_eq!(command_name(&XenCommand::HaDisable), "HaDisable");
        assert_eq!(command_name(&XenCommand::VmDestroy { vm_ref: "x".into() }), "VmDestroy");
    }
}

/// Cores per socket that give `vcpus` in total; None when `vcpus` is 0 (not changed by the user).
fn new_cores(cfg: &Value, vcpus: u32) -> Result<Option<u32>, String> {
    if vcpus == 0 {
        return Ok(None);
    }
    if cfg.get("vcpus").is_some() {
        return Err("this guest has its own limit of active vCPUs: change its CPUs in Proxmox".into());
    }
    let sockets = cfg.get("sockets").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())).unwrap_or(1).max(1) as u32;
    if vcpus % sockets != 0 {
        return Err(format!("{} vCPUs cannot be split over {} sockets: change the sockets in Guest Options", vcpus, sockets));
    }
    Ok(Some(vcpus / sockets))
}

#[cfg(test)]
mod cores_tests {
    use super::new_cores;
    use serde_json::json;

    #[test]
    fn sockets_are_not_multiplied() {
        let two = json!({"sockets": 2, "cores": 4});
        assert_eq!(new_cores(&two, 0), Ok(None), "a rename leaves the CPUs alone");
        assert_eq!(new_cores(&two, 4), Ok(Some(2)));
        assert!(new_cores(&two, 5).is_err());
        assert!(new_cores(&json!({"sockets": 1, "cores": 4, "vcpus": 2}), 4).is_err());
        assert_eq!(new_cores(&json!({"cores": 2}), 4), Ok(Some(4)));
    }
}
