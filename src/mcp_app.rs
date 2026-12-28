//! App side of the MCP server: answers the AI's reads from the open pools,
//! queues its changes for the user's approval, and the settings window.

use crate::ui::theme::Bold as _;
use crate::mcp::{self, McpRequest};
use crate::model::{ClusterState, SelectedItem, VmPowerState, VmRecord};
use crate::xenapi::XenCommand;
use crate::{chrono_now_string, DetailTab, LeftMode, XcpCenterApp};
use egui::{Color32, RichText};
use serde_json::{json, Value};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

const TOKEN_VAULT_ID: &str = "mcp-token";


/// What an approved change does.
enum Op {
    Xen(XenCommand),
    XoRunJob { pool_uuid: String, job_id: String, schedule_id: String, vm_uuid: String, label: String },
    /// Connect to a saved server (no pool needed)
    ConnectServer { server_id: String, name: String },
    /// Open a Remote tab session (no pool needed)
    OpenRemote { conn_id: String },
}

/// A change asked by the AI, waiting for the user.
struct Pending {
    id: u64,
    slot: u64,
    pool: String,
    summary: String,
    danger: bool,
    op: Op,
    reply: Sender<Result<Value, String>>,
    at: Instant,
}

#[derive(Default)]
pub struct McpUi {
    server: Option<mcp::McpServer>,
    rx: Option<Receiver<McpRequest>>,
    pending: Vec<Pending>,
    next_id: u64,
    pub settings_open: bool,
    show_token: bool,
    port_text: String,
    error: Option<String>,
    copied: Option<Instant>,
    /// Calls answered (for the settings window)
    served: u64,
}

fn gb(b: u64) -> f64 {
    (b as f64 / 1073741824.0 * 10.0).round() / 10.0
}

fn arg<'a>(args: &'a Value, k: &str) -> &'a str {
    args.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn kind(st: &ClusterState) -> &'static str {
    if st.is_proxmox() { "proxmox" } else { "xcp-ng" }
}

fn host_name(st: &ClusterState, r: &str) -> String {
    st.hosts.iter().find(|h| h.opaque_ref == r).map(|h| h.name_label.clone()).unwrap_or_default()
}

fn find_vm<'a>(st: &'a ClusterState, q: &str) -> Result<&'a VmRecord, String> {
    if q.is_empty() {
        return Err("say which VM (name, UUID or reference)".into());
    }
    if let Some(v) = st.vms.iter().find(|v| v.uuid == q || v.opaque_ref == q) {
        return Ok(v);
    }
    let by_name: Vec<&VmRecord> = st.vms.iter().filter(|v| !v.is_template && eq(&v.name_label, q)).collect();
    match by_name.len() {
        1 => Ok(by_name[0]),
        0 => Err(format!("no VM '{}' in {} (list_vms)", q, st.pool.name_label)),
        _ => Err(format!("{} VMs are called '{}': use the UUID ({})", by_name.len(), q, by_name.iter().map(|v| v.uuid.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn find_host<'a>(st: &'a ClusterState, q: &str) -> Result<&'a crate::model::HostRecord, String> {
    st.hosts
        .iter()
        .find(|h| h.uuid == q || h.opaque_ref == q || eq(&h.name_label, q) || h.address == q)
        .ok_or_else(|| format!("no host '{}' in {} (list_hosts)", q, st.pool.name_label))
}

fn vm_json(st: &ClusterState, v: &VmRecord) -> Value {
    let ha = if st.is_proxmox() {
        crate::pve::map::parse_vm_ref(&v.opaque_ref).and_then(|(k, id)| st.pve.ha_for(k, id)).map(|h| h.state.clone()).unwrap_or_default()
    } else {
        v.ha_restart_priority.clone()
    };
    json!({
        "name": v.name_label,
        "uuid": v.uuid,
        "type": if v.is_container() { "container" } else if v.is_template { "template" } else { "vm" },
        "power_state": v.power_state.as_str().to_lowercase(),
        "host": host_name(st, &v.host_ref),
        "vcpus": v.vcpus,
        "memory_gb": gb(v.memory_actual_bytes.max(v.memory_static_max)),
        "cpu_pct": (v.cpu_usage_pct as f64 * 10.0).round() / 10.0,
        "ip": if v.ip_addresses.is_empty() { vec![v.ip_address.clone()].into_iter().filter(|s| !s.is_empty()).collect() } else { v.ip_addresses.clone() },
        "os": v.os_name,
        "tags": v.tags,
        "ha": ha,
        "uptime_h": v.uptime_seconds / 3600,
    })
}

impl XcpCenterApp {
    fn mcp_token(&self) -> Option<String> {
        let t = &self.app_config.mcp.token;
        if t.is_empty() {
            return None;
        }
        crate::config::vault::decrypt(TOKEN_VAULT_ID, t).ok()
    }

    /// Start / stop the server to match the configuration.
    pub fn mcp_sync(&mut self, ctx: &egui::Context) {
        let want = self.app_config.mcp.enabled;
        let port = self.app_config.mcp.port();
        let running = self.mcp.server.as_ref().map(|s| s.port);
        if !want {
            if running.is_some() {
                self.mcp.server = None;
                self.mcp.rx = None;
                self.mcp_deny_all("The MCP server was turned off.");
            }
            return;
        }
        if running == Some(port) {
            return;
        }
        self.mcp.server = None;
        let Some(token) = self.mcp_token() else {
            self.mcp.error = Some("No access token: generate one.".into());
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let c = ctx.clone();
        match mcp::start(port, token, tx, std::sync::Arc::new(move || c.request_repaint())) {
            Ok(s) => {
                self.mcp.server = Some(s);
                self.mcp.rx = Some(rx);
                self.mcp.error = None;
                self.state.push_event(&chrono_now_string(), "INFO", "mcp", format!("MCP server listening on http://127.0.0.1:{}/mcp", port));
            }
            Err(e) => {
                self.mcp.error = Some(format!("Cannot start the MCP server: {}", e));
                self.app_config.mcp.enabled = false;
            }
        }
    }

    fn mcp_deny_all(&mut self, why: &str) {
        for p in self.mcp.pending.drain(..) {
            let _ = p.reply.send(Err(why.to_string()));
        }
    }

    /// Handle the calls that arrived since the last frame.
    pub fn mcp_poll(&mut self, ctx: &egui::Context) {
        self.mcp_sync(ctx);
        self.mcp_drain(ctx);
        self.mcp_approval_window(ctx);
        self.mcp_settings_window(ctx);
    }

    /// Answer the reads, queue the changes.
    fn mcp_drain(&mut self, ctx: &egui::Context) {
        let reqs: Vec<McpRequest> = match &self.mcp.rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        for r in reqs {
            self.mcp.served += 1;
            let def = mcp::tools::find(&r.tool);
            if def.map(|d| d.write).unwrap_or(false) {
                match self.mcp_plan(&r.tool, &r.args) {
                    Ok((slot, pool, summary, danger, op)) => {
                        self.mcp.next_id += 1;
                        self.state.push_event(&chrono_now_string(), "INFO", "mcp", format!("AI asks: {} ({}) — waiting for approval", summary, pool));
                        self.mcp.pending.push(Pending { id: self.mcp.next_id, slot, pool, summary, danger, op, reply: r.reply, at: Instant::now() });
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                    }
                    Err(e) => {
                        let _ = r.reply.send(Err(e));
                    }
                }
            } else {
                let res = self.mcp_read(&r.tool, &r.args);
                let _ = r.reply.send(res);
            }
        }
        // Not decided in time: the AI client gave up waiting
        let late: Vec<usize> = self.mcp.pending.iter().enumerate().filter(|(_, p)| p.at.elapsed() > mcp::APPROVAL_TIMEOUT).map(|(i, _)| i).collect();
        for i in late.into_iter().rev() {
            let p = self.mcp.pending.remove(i);
            let _ = p.reply.send(Err("Not approved in time.".into()));
        }
    }

    /// Slot of the pool named in `args` (or the only / active one).
    fn mcp_slot(&self, args: &Value) -> Result<u64, String> {
        let q = arg(args, "pool");
        let ids = self.all_slot_ids();
        if q.is_empty() {
            let connected: Vec<u64> = ids.iter().copied().filter(|&i| self.slot_state(i).map(|s| s.connected).unwrap_or(false)).collect();
            return match connected.len() {
                0 => Err("No pool is connected in the app (list_pools, connect_pool).".into()),
                1 => Ok(connected[0]),
                _ => Err("Several pools are open: say which one with `pool` (list_pools).".into()),
            };
        }
        ids.into_iter()
            .find(|&i| self.slot_state(i).map(|s| eq(&s.pool.name_label, q) || s.pool.uuid == q || s.connection_address.starts_with(q)).unwrap_or(false))
            .ok_or_else(|| format!("No open pool '{}' (list_pools).", q))
    }

    fn mcp_state(&self, args: &Value) -> Result<(u64, &ClusterState), String> {
        let id = self.mcp_slot(args)?;
        let st = self.slot_state(id).ok_or("pool closed")?;
        if !st.connected && !st.is_demo {
            return Err(format!("{} is not connected (connect_pool).", st.pool.name_label));
        }
        Ok((id, st))
    }

    fn mcp_read(&mut self, tool: &str, args: &Value) -> Result<Value, String> {
        match tool {
            "list_pools" => {
                let pools: Vec<Value> = self
                    .all_slot_ids()
                    .into_iter()
                    .filter_map(|i| self.slot_state(i))
                    .filter(|s| !s.pool.name_label.is_empty() || s.connected)
                    .map(|s| {
                        json!({
                            "pool": s.pool.name_label,
                            "uuid": s.pool.uuid,
                            "type": kind(s),
                            "connected": s.connected,
                            "demo": s.is_demo,
                            "address": s.connection_address,
                            "hosts": s.hosts.len(),
                            "vms_running": s.vms.iter().filter(|v| !v.is_template && v.power_state == VmPowerState::Running).count(),
                            "vms_total": s.vms.iter().filter(|v| !v.is_template).count(),
                            "ha_enabled": s.pool.ha_enabled || !s.pve.ha.is_empty(),
                        })
                    })
                    .collect();
                let saved: Vec<Value> = self
                    .app_config
                    .servers
                    .iter()
                    .map(|s| json!({"name": s.name, "host": s.host, "type": if s.is_proxmox() { "proxmox" } else { "xcp-ng" }}))
                    .collect();
                Ok(json!({"open": pools, "saved_servers": saved}))
            }
            "list_hosts" => {
                let (_, st) = self.mcp_state(args)?;
                Ok(json!(st
                    .hosts
                    .iter()
                    .map(|h| json!({
                        "name": h.name_label,
                        "uuid": h.uuid,
                        "address": h.address,
                        "master": h.is_master,
                        "maintenance": !h.enabled,
                        "cpus": h.cpu_count,
                        "cpu_model": h.cpu_model,
                        "cpu_pct": (h.cpu_usage_pct as f64 * 10.0).round() / 10.0,
                        "memory_total_gb": gb(h.memory_total_bytes),
                        "memory_free_gb": gb(h.memory_free_bytes),
                        "version": h.version,
                        "vms_running": st.vms.iter().filter(|v| v.host_ref == h.opaque_ref && v.power_state == VmPowerState::Running).count(),
                    }))
                    .collect::<Vec<_>>()))
            }
            "list_vms" => {
                let (_, st) = self.mcp_state(args)?;
                let q = arg(args, "query").to_lowercase();
                let ps = arg(args, "power_state").to_lowercase();
                let tpl = args.get("include_templates").and_then(Value::as_bool).unwrap_or(false);
                let v: Vec<Value> = st
                    .vms
                    .iter()
                    .filter(|v| tpl || !v.is_template)
                    .filter(|v| ps.is_empty() || v.power_state.as_str().eq_ignore_ascii_case(&ps))
                    .filter(|v| {
                        q.is_empty()
                            || v.name_label.to_lowercase().contains(&q)
                            || v.os_name.to_lowercase().contains(&q)
                            || v.tags.iter().any(|t| t.to_lowercase().contains(&q))
                            || v.ip_address.contains(&q)
                            || v.ip_addresses.iter().any(|i| i.contains(&q))
                    })
                    .take(1000)
                    .map(|v| vm_json(st, v))
                    .collect();
                Ok(json!(v))
            }
            "get_vm" => {
                let (_, st) = self.mcp_state(args)?;
                let v = find_vm(st, arg(args, "vm"))?;
                let mut out = vm_json(st, v);
                out["description"] = json!(v.name_description);
                let disks: Vec<Value> = st
                    .vbds
                    .iter()
                    .filter(|b| b.vm_ref == v.opaque_ref)
                    .map(|b| {
                        let vdi = st.vdis.iter().find(|d| d.opaque_ref == b.vdi_ref);
                        let sr = vdi.and_then(|d| st.srs.iter().find(|s| s.opaque_ref == d.sr_ref)).map(|s| s.name_label.clone()).unwrap_or_default();
                        json!({"device": b.userdevice, "type": b.vbd_type, "name": vdi.map(|d| d.name_label.clone()).unwrap_or_default(), "size_gb": vdi.map(|d| gb(d.virtual_size_bytes)).unwrap_or(0.0), "storage": sr, "attached": b.currently_attached})
                    })
                    .collect();
                out["disks"] = json!(disks);
                let nics: Vec<Value> = st
                    .vifs
                    .iter()
                    .filter(|n| n.vm_ref == v.opaque_ref)
                    .map(|n| json!({"device": n.device, "mac": n.mac, "network": st.networks.iter().find(|x| x.opaque_ref == n.network_ref).map(|x| x.name_label.clone()).unwrap_or_default(), "ip": n.ip_address}))
                    .collect();
                out["network_interfaces"] = json!(nics);
                let snaps: Vec<Value> = st
                    .snapshots
                    .iter()
                    .filter(|s| s.vm_ref == v.opaque_ref)
                    .map(|s| json!({"name": s.name_label, "uuid": s.uuid, "time": s.snapshot_time, "current": s.is_current}))
                    .collect();
                out["snapshots"] = json!(snaps);
                out["backups"] = self.mcp_backups_of(st, v);
                let remote: Vec<Value> = self
                    .app_config
                    .remotes
                    .iter()
                    .filter(|r| (!v.uuid.is_empty() && r.vm_uuid.ends_with(&v.uuid)) || (!v.ip_address.is_empty() && r.host == v.ip_address))
                    .map(|r| json!({"name": r.title(), "protocol": r.protocol.label(), "path": r.path_label()}))
                    .collect();
                out["remote_connections"] = json!(remote);
                Ok(out)
            }
            "list_storage" => {
                let (_, st) = self.mcp_state(args)?;
                Ok(json!(st
                    .srs
                    .iter()
                    .map(|s| json!({
                        "name": s.name_label,
                        "uuid": s.uuid,
                        "type": s.sr_type,
                        "shared": s.shared,
                        "size_gb": gb(s.physical_size_bytes),
                        "used_gb": gb(s.physical_utilisation_bytes),
                        "free_gb": gb(s.physical_size_bytes.saturating_sub(s.physical_utilisation_bytes)),
                        "default": s.opaque_ref == st.pool.default_sr_ref,
                    }))
                    .collect::<Vec<_>>()))
            }
            "list_backups" => {
                let (_, st) = self.mcp_state(args)?;
                let only = arg(args, "vm");
                let vms: Vec<&VmRecord> = if only.is_empty() { st.vms.iter().filter(|v| !v.is_template).collect() } else { vec![find_vm(st, only)?] };
                let per_vm: Vec<Value> = vms
                    .iter()
                    .map(|v| {
                        let mut b = self.mcp_backups_of(st, v);
                        b["vm"] = json!(v.name_label);
                        b
                    })
                    .collect();
                let jobs = if st.is_proxmox() {
                    json!(st.pve.jobs.iter().map(|j| json!({"id": j.id, "schedule": j.schedule, "storage": j.storage, "guests": if j.all { "all".to_string() } else { j.vmids.clone() }, "enabled": j.enabled, "mode": j.mode, "retention": j.prune, "comment": j.comment})).collect::<Vec<_>>())
                } else {
                    match self.xo_sessions.get(&st.pool.uuid) {
                        Some(x) if x.state.connected => json!(x
                            .state
                            .jobs
                            .iter()
                            .map(|j| json!({"id": j.id, "name": j.name, "mode": j.mode, "schedules": j.schedules.iter().map(|s| json!({"id": s.id, "name": s.name, "cron": s.cron, "enabled": s.enabled})).collect::<Vec<_>>()}))
                            .collect::<Vec<_>>()),
                        _ => json!("Xen Orchestra is not connected for this pool: backups of XCP-ng pools come from Xen Orchestra (Backups tab)."),
                    }
                };
                Ok(json!({"jobs": jobs, "vms": per_vm}))
            }
            "recent_events" => {
                let (_, st) = self.mcp_state(args)?;
                let n = args.get("limit").and_then(Value::as_u64).unwrap_or(30).clamp(1, 200) as usize;
                Ok(json!(st.events.iter().take(n).map(|e| json!({"time": e.timestamp, "level": e.level, "source": e.source, "text": e.description})).collect::<Vec<_>>()))
            }
            "list_remote_connections" => {
                let q = arg(args, "query").to_lowercase();
                Ok(json!(self
                    .app_config
                    .remotes
                    .iter()
                    .filter(|r| q.is_empty() || r.title().to_lowercase().contains(&q) || r.host.to_lowercase().contains(&q) || r.path_label().to_lowercase().contains(&q) || r.tags.iter().any(|t| t.to_lowercase().contains(&q)))
                    .map(|r| json!({"name": r.title(), "protocol": r.protocol.label(), "host": r.host, "port": r.port(), "folder": r.path().join(" / "), "user": r.username, "description": r.description, "tags": r.tags}))
                    .collect::<Vec<_>>()))
            }
            "open_console" => {
                let slot = self.mcp_slot(args)?;
                let (vm_ref, name) = {
                    let st = self.slot_state(slot).ok_or("pool closed")?;
                    let v = find_vm(st, arg(args, "vm"))?;
                    (v.opaque_ref.clone(), v.name_label.clone())
                };
                self.activate_slot(slot);
                self.left_mode = LeftMode::Hypervisor;
                self.selected = SelectedItem::Vm(vm_ref);
                self.active_tab = DetailTab::Console;
                Ok(json!({"status": "console shown in the app", "vm": name}))
            }
            "refresh" => {
                let slot = self.mcp_slot(args)?;
                if let Some(c) = self.slot_client(slot) {
                    c.send(XenCommand::RefreshRecords);
                }
                Ok(json!({"status": "refreshing"}))
            }
            _ => Err(format!("unknown tool {}", tool)),
        }
    }

    fn mcp_backups_of(&self, st: &ClusterState, v: &VmRecord) -> Value {
        if st.is_proxmox() {
            let Some((_, vmid)) = crate::pve::map::parse_vm_ref(&v.opaque_ref) else { return json!({}) };
            let last = st.pve.last_backup_of(vmid).map(|r| json!({"time": crate::pve::map::fmt_unix(r.starttime), "status": if r.running { "running".to_string() } else { r.status.clone() }}));
            let points: Vec<Value> = st.pve.backups_of(vmid).iter().take(20).map(|b| json!({"time": crate::pve::map::fmt_unix(b.ctime), "storage": b.storage, "size_gb": gb(b.size), "volid": b.volid})).collect();
            json!({"last_run": last, "restore_points": points})
        } else {
            match self.xo_sessions.get(&st.pool.uuid) {
                Some(x) if x.state.connected => {
                    let runs: Vec<Value> = x
                        .state
                        .runs_by_vm
                        .get(&v.uuid)
                        .map(|r| r.iter().take(5).map(|r| json!({"job": r.job_name, "state": r.state.label(), "start_ms": r.start_ms, "message": r.message})).collect())
                        .unwrap_or_default();
                    let points: Vec<Value> = x
                        .state
                        .points_by_vm
                        .get(&v.uuid)
                        .map(|p| p.iter().take(20).map(|p| json!({"mode": p.mode, "time_ms": p.timestamp_ms, "size_gb": gb(p.size), "remote": x.state.remote_name(&p.remote_id)})).collect())
                        .unwrap_or_default();
                    json!({"last_runs": runs, "restore_points": points})
                }
                _ => json!({"note": "Xen Orchestra not connected for this pool"}),
            }
        }
    }

    /// Check a change and describe it for the approval window.
    fn mcp_plan(&self, tool: &str, args: &Value) -> Result<(u64, String, String, bool, Op), String> {
        // These need no open pool (connect_pool is how one gets opened); the
        // slot does not matter for them.
        const NO_POOL: &str = "—";
        match tool {
            "connect_pool" => {
                let q = arg(args, "server");
                if q.is_empty() {
                    return Err("say which saved server (name or host, list_pools)".into());
                }
                let srv = self.app_config.servers.iter().find(|s| eq(&s.name, q) || eq(&s.host, q)).ok_or_else(|| format!("No saved server '{}' (list_pools).", q))?;
                return Ok((
                    self.active_slot_id,
                    NO_POOL.into(),
                    format!("connect to saved server '{}' ({})", srv.name, srv.host),
                    false,
                    Op::ConnectServer { server_id: srv.id.clone(), name: srv.name.clone() },
                ));
            }
            "open_remote" => {
                let q = arg(args, "name");
                if q.is_empty() {
                    return Err("say which Remote connection (name or host, list_remote_connections)".into());
                }
                let c = self
                    .app_config
                    .remotes
                    .iter()
                    .find(|r| eq(r.title(), q) || eq(&r.host, q))
                    .ok_or_else(|| format!("No Remote connection '{}' (list_remote_connections).", q))?;
                return Ok((
                    self.active_slot_id,
                    NO_POOL.into(),
                    format!("open Remote session to '{}' ({} {}:{})", c.title(), c.protocol.label(), c.host, c.port()),
                    false,
                    Op::OpenRemote { conn_id: c.id.clone() },
                ));
            }
            _ => {}
        }
        let (slot, st) = self.mcp_state(args)?;
        if st.is_demo {
            return Err("Demo data: connect a real pool first.".into());
        }
        let pool = st.pool.name_label.clone();
        let vm = || find_vm(st, arg(args, "vm"));
        let snapshot = |v: &VmRecord| -> Result<String, String> {
            let q = arg(args, "snapshot");
            st.snapshots
                .iter()
                .find(|s| s.vm_ref == v.opaque_ref && (s.uuid == q || s.opaque_ref == q || eq(&s.name_label, q)))
                .map(|s| s.opaque_ref.clone())
                .ok_or_else(|| format!("No snapshot '{}' of {} (get_vm).", q, v.name_label))
        };
        Ok(match tool {
            "vm_power" => {
                let v = vm()?;
                let a = arg(args, "action");
                if !["start", "shutdown", "reboot", "force_shutdown", "force_reboot", "suspend", "resume"].contains(&a) {
                    return Err(format!("unknown action '{}'", a));
                }
                let danger = a.starts_with("force") || a == "shutdown" || a == "reboot";
                (slot, pool, format!("{} VM '{}'", a.replace('_', " "), v.name_label), danger, Op::Xen(XenCommand::VmPower { vm_ref: v.opaque_ref.clone(), action: a.to_string() }))
            }
            "vm_snapshot" => {
                let v = vm()?;
                let name = arg(args, "name");
                let name = if name.is_empty() { format!("AI snapshot {}", chrono_now_string()) } else { name.to_string() };
                (slot, pool, format!("snapshot '{}' of VM '{}'", name, v.name_label), false, Op::Xen(XenCommand::VmSnapshot { vm_ref: v.opaque_ref.clone(), name }))
            }
            "vm_snapshot_revert" => {
                let v = vm()?;
                let s = snapshot(v)?;
                (slot, pool, format!("REVERT VM '{}' to snapshot '{}' (its current state is lost)", v.name_label, arg(args, "snapshot")), true, Op::Xen(XenCommand::VmRevertSnapshot { snapshot_ref: s }))
            }
            "vm_snapshot_delete" => {
                let v = vm()?;
                let s = snapshot(v)?;
                (slot, pool, format!("DELETE snapshot '{}' of VM '{}'", arg(args, "snapshot"), v.name_label), true, Op::Xen(XenCommand::VmDeleteSnapshot { snapshot_ref: s }))
            }
            "vm_migrate" => {
                let v = vm()?;
                let h = find_host(st, arg(args, "host"))?;
                if h.opaque_ref == v.host_ref {
                    return Err(format!("{} already runs on {}", v.name_label, h.name_label));
                }
                (slot, pool, format!("migrate VM '{}' from {} to {}", v.name_label, host_name(st, &v.host_ref), h.name_label), false, Op::Xen(XenCommand::VmPoolMigrate { vm_ref: v.opaque_ref.clone(), host_ref: h.opaque_ref.clone() }))
            }
            "host_maintenance" => {
                let h = find_host(st, arg(args, "host"))?;
                let r = h.opaque_ref.clone();
                let running = st.vms.iter().filter(|v| v.host_ref == h.opaque_ref && v.power_state == VmPowerState::Running).count();
                match arg(args, "action") {
                    "enter" | "exit" if st.is_proxmox() => return Err("Proxmox node maintenance mode is not available through the API (ha-manager crm-command node-maintenance on the node).".into()),
                    "enter" => (slot, pool, format!("put host {} in maintenance (no new VMs; {} running VM(s) stay)", h.name_label, running), true, Op::Xen(XenCommand::HostDisable { host_ref: r })),
                    "exit" => (slot, pool, format!("take host {} out of maintenance", h.name_label), false, Op::Xen(XenCommand::HostEnable { host_ref: r })),
                    "reboot" => (slot, pool, format!("REBOOT host {} ({} running VM(s))", h.name_label, running), true, Op::Xen(XenCommand::HostReboot { host_ref: r })),
                    "shutdown" => (slot, pool, format!("SHUT DOWN host {} ({} running VM(s))", h.name_label, running), true, Op::Xen(XenCommand::HostShutdown { host_ref: r })),
                    a => return Err(format!("unknown action '{}'", a)),
                }
            }
            "backup_run" => {
                let v = vm()?;
                if st.is_proxmox() {
                    let (_, vmid) = crate::pve::map::parse_vm_ref(&v.opaque_ref).ok_or("not a Proxmox guest")?;
                    let mut storage = arg(args, "storage").to_string();
                    if storage.is_empty() {
                        storage = st
                            .pve
                            .jobs
                            .iter()
                            .find(|j| j.all || j.vmids.split(',').any(|x| x.trim() == vmid.to_string()))
                            .or(st.pve.jobs.first())
                            .map(|j| j.storage.clone())
                            .ok_or("No backup job to take the storage from: give `storage` (list_storage).")?;
                    }
                    (slot, pool, format!("back up VM '{}' now to storage {}", v.name_label, storage), false, Op::Xen(XenCommand::PveBackupRun { vm_ref: v.opaque_ref.clone(), storage }))
                } else {
                    let x = self.xo_sessions.get(&st.pool.uuid).filter(|x| x.state.connected).ok_or("Xen Orchestra is not connected for this pool (Backups tab).")?;
                    let q = arg(args, "job");
                    let covers = |j: &crate::xo::Job| j.vms.as_ref().map(|l| l.contains(&v.uuid)).unwrap_or(false) || x.state.runs_by_vm.get(&v.uuid).map(|r| r.iter().any(|r| r.job_id == j.id)).unwrap_or(false);
                    let job = x
                        .state
                        .jobs
                        .iter()
                        .find(|j| if q.is_empty() { covers(j) } else { j.id == q || eq(&j.name, q) })
                        .ok_or_else(|| if q.is_empty() { format!("No Xen Orchestra job covers '{}': give `job` (list_backups).", v.name_label) } else { format!("No job '{}'", q) })?;
                    let schedule = job.schedules.first().map(|s| s.id.clone()).or_else(|| job.schedule_ids.first().cloned()).ok_or("The job has no schedule.")?;
                    (
                        slot,
                        pool,
                        format!("run Xen Orchestra job '{}' for VM '{}' now", job.name, v.name_label),
                        false,
                        Op::XoRunJob { pool_uuid: st.pool.uuid.clone(), job_id: job.id.clone(), schedule_id: schedule, vm_uuid: v.uuid.clone(), label: format!("{} ({})", job.name, v.name_label) },
                    )
                }
            }
            _ => return Err(format!("unknown tool {}", tool)),
        })
    }

    fn mcp_execute(&mut self, p: Pending) {
        let now = chrono_now_string();
        if let Op::Xen(XenCommand::VmPower { vm_ref, action }) = &p.op {
            // Tracked like a command given in the window (status dot)
            if p.slot == self.active_slot_id {
                self.state.begin_power(vm_ref, action);
            } else if let Some(s) = self.other_slots.iter_mut().find(|s| s.id == p.slot) {
                s.state.begin_power(vm_ref, action);
            }
        }
        match p.op {
            Op::Xen(cmd) => match self.slot_client(p.slot) {
                Some(c) => {
                    c.send(cmd);
                    self.state.push_event(&now, "INFO", "mcp", format!("AI request approved: {} ({})", p.summary, p.pool));
                    let _ = p.reply.send(Ok(json!({"status": "approved and started", "operation": p.summary, "note": "See recent_events for the result."})));
                }
                None => {
                    let _ = p.reply.send(Err("The pool was closed.".into()));
                }
            },
            Op::XoRunJob { pool_uuid, job_id, schedule_id, vm_uuid, label } => match self.xo_sessions.get(&pool_uuid) {
                Some(x) => {
                    x.client.run_job(job_id, schedule_id, vm_uuid, label);
                    self.state.push_event(&now, "INFO", "mcp", format!("AI request approved: {} ({})", p.summary, p.pool));
                    let _ = p.reply.send(Ok(json!({"status": "approved and started", "operation": p.summary, "note": "See list_backups for the result."})));
                }
                None => {
                    let _ = p.reply.send(Err("Xen Orchestra is no longer connected.".into()));
                }
            },
            Op::ConnectServer { server_id, name } => {
                if self.app_config.servers.iter().any(|s| s.id == server_id) {
                    self.state.push_event(&now, "INFO", "mcp", format!("AI request approved: {}", p.summary));
                    self.connect_saved_server(&server_id);
                    let _ = p.reply.send(Ok(json!({"status": "connecting", "server": name, "note": "Call list_pools in a few seconds."})));
                } else {
                    let _ = p.reply.send(Err(format!("The saved server '{}' no longer exists.", name)));
                }
            }
            Op::OpenRemote { conn_id } => match self.app_config.remotes.iter().find(|r| r.id == conn_id).cloned() {
                Some(c) => {
                    self.state.push_event(&now, "INFO", "mcp", format!("AI request approved: {}", p.summary));
                    self.left_mode = LeftMode::Remote;
                    self.remote.selected = Some(c.id.clone());
                    self.remote.connect(&c);
                    let _ = p.reply.send(Ok(json!({"status": "session opened in the app", "name": c.title(), "protocol": c.protocol.label()})));
                }
                None => {
                    let _ = p.reply.send(Err("The Remote connection no longer exists.".into()));
                }
            },
        }
    }

    fn mcp_approval_window(&mut self, ctx: &egui::Context) {
        if self.mcp.pending.is_empty() {
            return;
        }
        let mut approve = Vec::new();
        let mut deny = Vec::new();
        egui::Window::new("💬 AI assistant asks")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -40.0])
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(RichText::new("An AI client connected through MCP wants to run:").color(crate::ui::theme::map(Color32::GRAY)));
                ui.add_space(4.0);
                for p in &self.mcp.pending {
                    ui.group(|ui| {
                        let col = if p.danger { crate::ui::theme::rgb(190, 50, 30) } else { crate::ui::theme::rgb(30, 40, 55) };
                        ui.label(RichText::new(&p.summary).bold().color(col));
                        ui.label(RichText::new(format!("Pool: {} · asked {} s ago", p.pool, p.at.elapsed().as_secs())).small().color(crate::ui::theme::map(Color32::GRAY)));
                        ui.horizontal(|ui| {
                            if ui.button(RichText::new("✔ Approve").bold()).clicked() {
                                approve.push(p.id);
                            }
                            if ui.button("✖ Deny").clicked() {
                                deny.push(p.id);
                            }
                        });
                    });
                }
                if self.mcp.pending.len() > 1 && ui.button("Deny all").clicked() {
                    deny.extend(self.mcp.pending.iter().map(|p| p.id));
                }
            });
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        for id in deny {
            if let Some(i) = self.mcp.pending.iter().position(|p| p.id == id) {
                let p = self.mcp.pending.remove(i);
                self.state.push_event(&chrono_now_string(), "INFO", "mcp", format!("AI request denied: {}", p.summary));
                let _ = p.reply.send(Err(format!("The user denied: {}", p.summary)));
            }
        }
        for id in approve {
            if let Some(i) = self.mcp.pending.iter().position(|p| p.id == id) {
                let p = self.mcp.pending.remove(i);
                self.mcp_execute(p);
            }
        }
    }

    fn mcp_settings_window(&mut self, ctx: &egui::Context) {
        if !self.mcp.settings_open {
            return;
        }
        let mut open = true;
        let mut save = false;
        let running = self.mcp.server.as_ref().map(|s| s.port);
        if self.mcp.port_text.is_empty() {
            self.mcp.port_text = self.app_config.mcp.port().to_string();
        }
        let token = self.mcp_token();
        egui::Window::new("💬 AI assistant (MCP server)").open(&mut open).collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
            ui.label("Lets an AI client (Claude Desktop, Claude Code, other MCP clients) on this PC read the open pools, VMs, hosts, storage and backups, and ask for operations. Every change waits for your approval in this window; credentials are never given out.");
            ui.add_space(6.0);
            let mut en = self.app_config.mcp.enabled;
            if crate::ui::theme::checkbox(ui, &mut en, "Enable the MCP server (this PC only, 127.0.0.1)").changed() {
                if en && token.is_none() {
                    if let Ok(t) = crate::config::vault::encrypt(TOKEN_VAULT_ID, &mcp::new_token()) {
                        self.app_config.mcp.token = t;
                    }
                }
                self.app_config.mcp.enabled = en;
                save = true;
            }
            ui.horizontal(|ui| {
                ui.label("Port");
                ui.add(egui::TextEdit::singleline(&mut self.mcp.port_text).desired_width(70.0));
                if ui.button("Apply").clicked() {
                    match self.mcp.port_text.trim().parse::<u16>() {
                        Ok(p) if p >= 1024 => {
                            self.app_config.mcp.port = p;
                            save = true;
                        }
                        _ => self.mcp.error = Some("Port: a number from 1024 to 65535.".into()),
                    }
                }
                match running {
                    Some(p) => ui.label(RichText::new(format!("⏺ listening on 127.0.0.1:{}", p)).color(crate::ui::theme::rgb(20, 140, 60))),
                    None => ui.label(RichText::new("○ stopped").color(crate::ui::theme::map(Color32::GRAY))),
                };
            });
            if let Some(e) = &self.mcp.error {
                ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40)));
            }
            ui.separator();
            let url = format!("http://127.0.0.1:{}/mcp", self.app_config.mcp.port());
            match &token {
                Some(t) => {
                    ui.horizontal(|ui| {
                        ui.label("Access token:");
                        let shown = if self.mcp.show_token { t.clone() } else { "•".repeat(24) };
                        ui.monospace(shown);
                    });
                    ui.horizontal(|ui| {
                        crate::ui::theme::checkbox(ui, &mut self.mcp.show_token, "Show");
                        if ui.button("📋 Copy token").clicked() {
                            ui.output_mut(|o| o.copied_text = t.clone());
                            self.mcp.copied = Some(Instant::now());
                        }
                        if ui.button("🔄 New token").on_hover_text("The clients configured with the old one stop working").clicked() {
                            if let Ok(n) = crate::config::vault::encrypt(TOKEN_VAULT_ID, &mcp::new_token()) {
                                self.app_config.mcp.token = n;
                                self.mcp.server = None; // restarts with the new token
                                save = true;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new("Claude Code:").bold());
                    let cmd = format!("claude mcp add --transport http hypervisor {} --header \"Authorization: Bearer {}\"", url, if self.mcp.show_token { t.as_str() } else { "<token>" });
                    ui.add(egui::TextEdit::multiline(&mut cmd.clone()).desired_rows(2).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                    ui.label(RichText::new("Other clients (JSON configuration):").bold());
                    let cfg = format!(
                        "{{\n  \"mcpServers\": {{\n    \"hypervisor\": {{\n      \"type\": \"http\",\n      \"url\": \"{}\",\n      \"headers\": {{ \"Authorization\": \"Bearer {}\" }}\n    }}\n  }}\n}}",
                        url,
                        if self.mcp.show_token { t.as_str() } else { "<token>" }
                    );
                    ui.add(egui::TextEdit::multiline(&mut cfg.clone()).desired_rows(8).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                    ui.horizontal(|ui| {
                        if ui.button("📋 Copy Claude Code command").clicked() {
                            ui.output_mut(|o| o.copied_text = format!("claude mcp add --transport http hypervisor {} --header \"Authorization: Bearer {}\"", url, t));
                            self.mcp.copied = Some(Instant::now());
                        }
                        if ui.button("📋 Copy JSON").clicked() {
                            ui.output_mut(|o| o.copied_text = format!("{{\n  \"mcpServers\": {{\n    \"hypervisor\": {{\n      \"type\": \"http\",\n      \"url\": \"{}\",\n      \"headers\": {{ \"Authorization\": \"Bearer {}\" }}\n    }}\n  }}\n}}", url, t));
                            self.mcp.copied = Some(Instant::now());
                        }
                        if self.mcp.copied.map(|c| c.elapsed().as_secs() < 3).unwrap_or(false) {
                            ui.label(RichText::new("copied (with the token)").color(crate::ui::theme::rgb(20, 140, 60)));
                        }
                    });
                    ui.label(RichText::new("The token gives access to what this app can do once you approve: keep it like a password.").small().color(crate::ui::theme::rgb(190, 110, 0)));
                }
                None => {
                    ui.label(RichText::new("Enable the server to generate the access token.").color(crate::ui::theme::map(Color32::GRAY)));
                }
            }
            ui.separator();
            ui.label(RichText::new(format!("Tools: {} · calls served this session: {} · waiting for approval: {}", mcp::tools::TOOLS.len(), self.mcp.served, self.mcp.pending.len())).small().color(crate::ui::theme::map(Color32::GRAY)));
        });
        if !open {
            self.mcp.settings_open = false;
        }
        if save {
            if let Err(e) = self.save_config() {
                self.mcp.error = Some(format!("Settings not saved: {}", e));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn demo_app() -> XcpCenterApp {
        XcpCenterApp::new(None, DetailTab::General, None, false)
    }

    #[test]
    fn reads_answer_from_the_open_pool_and_changes_need_a_real_one() {
        let mut app = demo_app();
        let pools = app.mcp_read("list_pools", &json!({})).unwrap();
        let pool = pools["open"][0]["pool"].as_str().unwrap().to_string();
        let a = json!({"pool": pool});
        let vms = app.mcp_read("list_vms", &a).unwrap();
        let first = vms[0]["name"].as_str().unwrap().to_string();
        assert!(vms.as_array().unwrap().iter().all(|v| v["type"] != "template"));
        let vm = app.mcp_read("get_vm", &json!({"pool": pool, "vm": first})).unwrap();
        assert!(vm["disks"].is_array() && vm["snapshots"].is_array());
        assert!(app.mcp_read("get_vm", &json!({"pool": pool, "vm": "no-such-vm"})).is_err());
        assert!(app.mcp_read("list_hosts", &a).unwrap().as_array().unwrap().len() > 0);
        assert!(app.mcp_read("list_storage", &a).is_ok() && app.mcp_read("recent_events", &a).is_ok() && app.mcp_read("list_backups", &a).is_ok());
        let e = app.mcp_plan("vm_power", &json!({"pool": pool, "vm": first, "action": "start"})).err().unwrap();
        assert!(e.contains("Demo"), "{}", e);
        // nothing in the answers looks like a secret
        let all = format!("{}{}", pools, app.mcp_read("list_remote_connections", &json!({})).unwrap());
        assert!(!all.to_lowercase().contains("password"));
    }

    #[test]
    fn end_to_end_over_http() {
        let mut app = demo_app();
        let ctx = egui::Context::default();
        let token = mcp::new_token();
        let port = 40000 + (std::process::id() % 2000) as u16;
        let (tx, rx) = std::sync::mpsc::channel();
        app.mcp.server = Some(mcp::start(port, token.clone(), tx, std::sync::Arc::new(|| {})).unwrap());
        app.mcp.rx = Some(rx);
        let client = std::thread::spawn(move || {
            let call = |body: &str| -> String {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", token, body.len(), body).unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).unwrap();
                out.split_once("\r\n\r\n").unwrap().1.to_string()
            };
            let pools = call(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_pools","arguments":{}}}"#);
            let write = call(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"vm_power","arguments":{"vm":"x","action":"start"}}}"#);
            (pools, write)
        });
        for _ in 0..300 {
            app.mcp_drain(&ctx);
            if client.is_finished() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (pools, write) = client.join().unwrap();
        let v: Value = serde_json::from_str(&pools).unwrap();
        assert_eq!(v["result"]["isError"], false);
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("saved_servers"));
        let w: Value = serde_json::from_str(&write).unwrap();
        assert_eq!(w["result"]["isError"], true, "a change on demo data is refused at once, not queued");
        assert!(app.mcp.pending.is_empty());
    }

    #[test]
    fn changes_wait_for_approval() {
        let mut app = demo_app();
        app.state.is_demo = false;
        app.state.connected = true;
        let ctx = egui::Context::default();
        let vm = app.state.vms.iter().find(|v| !v.is_template).unwrap().name_label.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        app.mcp.rx = Some(rx);
        let (rtx, rrx) = std::sync::mpsc::channel();
        tx.send(McpRequest { tool: "vm_power".into(), args: json!({"vm": vm, "action": "reboot"}), reply: rtx }).unwrap();
        app.mcp_drain(&ctx);
        assert_eq!(app.mcp.pending.len(), 1);
        assert!(rrx.try_recv().is_err(), "no answer before the user decides");
        assert!(app.mcp.pending[0].danger);
        let p = app.mcp.pending.remove(0);
        app.mcp_execute(p);
        let r = rrx.try_recv().unwrap().unwrap();
        assert_eq!(r["status"], "approved and started");
        // denied
        let (rtx, rrx) = std::sync::mpsc::channel();
        tx.send(McpRequest { tool: "vm_snapshot".into(), args: json!({"vm": vm, "name": "s"}), reply: rtx }).unwrap();
        app.mcp_drain(&ctx);
        app.mcp_deny_all("no");
        assert!(rrx.try_recv().unwrap().is_err());
    }

    #[test]
    fn connect_and_remote_wait_for_approval_even_without_a_pool() {
        let mut app = demo_app(); // demo data: no real pool, as before connect_pool
        app.app_config.servers.push(crate::config::ServerConnectionConfig { id: "mcp-test-srv".into(), name: "McpTestServer".into(), host: "10.9.8.7".into(), ..Default::default() });
        app.app_config.remotes.push(crate::config::RemoteConnection { id: "mcp-test-rdp".into(), name: "McpTestDesk".into(), host: "10.9.8.6".into(), ..Default::default() });
        let ctx = egui::Context::default();
        let (tx, rx) = std::sync::mpsc::channel();
        app.mcp.rx = Some(rx);
        let ask = |tool: &str, args: Value| {
            let (rtx, rrx) = std::sync::mpsc::channel();
            tx.send(McpRequest { tool: tool.into(), args, reply: rtx }).unwrap();
            rrx
        };
        let r1 = ask("connect_pool", json!({"server": "mcptestserver"}));
        let r2 = ask("open_remote", json!({"name": "10.9.8.6"}));
        let r3 = ask("connect_pool", json!({"server": "no-such-server"}));
        let r4 = ask("open_remote", json!({"name": "no-such-remote"}));
        app.mcp_drain(&ctx);
        assert_eq!(app.mcp.pending.len(), 2, "queued, not run");
        assert!(r1.try_recv().is_err() && r2.try_recv().is_err(), "no answer before the user decides");
        assert!(r3.try_recv().unwrap().unwrap_err().contains("No saved server"));
        assert!(r4.try_recv().unwrap().unwrap_err().contains("No Remote connection"));
        let p = &app.mcp.pending;
        assert_eq!(p[0].summary, "connect to saved server 'McpTestServer' (10.9.8.7)");
        assert!(p[1].summary.starts_with("open Remote session to 'McpTestDesk' ("), "{}", p[1].summary);
        assert!(p[1].summary.contains(" 10.9.8.6:") && p[1].summary.ends_with(")"), "{}", p[1].summary);
        assert!(p.iter().all(|p| p.pool == "—" && !p.danger));
        assert!(matches!(p[0].op, Op::ConnectServer { .. }) && matches!(p[1].op, Op::OpenRemote { .. }));
        // no longer answered as reads
        assert!(app.mcp_read("connect_pool", &json!({"server": "McpTestServer"})).is_err());
        assert!(app.mcp_read("open_remote", &json!({"name": "McpTestDesk"})).is_err());
        app.mcp_deny_all("no");
        assert!(r1.try_recv().unwrap().is_err() && r2.try_recv().unwrap().is_err());
    }
}
