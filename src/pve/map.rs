//! Proxmox VE objects mapped onto the app model (the XCP-ng records), so the
//! tree and the tabs work unchanged: cluster -> pool, node -> host,
//! QEMU VM / LXC container -> VM, storage -> SR, bridge -> network,
//! physical interface -> PIF, guest disk -> VBD + VDI, guest NIC -> VIF.
//!
//! References are synthetic and stable: `pve:node:<name>`, `pve:qemu:<vmid>`,
//! `pve:lxc:<vmid>`, `pve:sr:<storage>` (shared) or `pve:sr:<node>:<storage>`.

use crate::model::{
    HostRecord, NetworkRecord, PbdRecord, PifRecord, PoolRecord, SnapshotRecord, SnapshotType, SrRecord, TaskRecord, TaskStatus, VbdRecord,
    VdiRecord, VifRecord, VmPowerState, VmRecord,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub const BACKEND: &str = "proxmox";

#[derive(Default)]
pub struct Records {
    pub pool: Option<PoolRecord>,
    pub hosts: Vec<HostRecord>,
    pub vms: Vec<VmRecord>,
    pub srs: Vec<SrRecord>,
    pub pbds: Vec<PbdRecord>,
    pub networks: Vec<NetworkRecord>,
    pub pifs: Vec<PifRecord>,
    pub vifs: Vec<VifRecord>,
    pub vbds: Vec<VbdRecord>,
    pub vdis: Vec<VdiRecord>,
    pub tasks: Vec<TaskRecord>,
    pub snapshots: Vec<SnapshotRecord>,
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}
fn u(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0),
        Some(Value::String(x)) => x.parse().unwrap_or(0),
        _ => 0,
    }
}
fn f(v: &Value, k: &str) -> f64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(x)) => x.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}
fn arr(v: &Value) -> &[Value] {
    v.as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

pub fn host_ref(node: &str) -> String {
    format!("pve:node:{}", node)
}
pub fn vm_ref(kind: &str, vmid: u64) -> String {
    format!("pve:{}:{}", kind, vmid)
}
/// `pve:qemu:100` -> ("qemu", 100)
pub fn parse_vm_ref(r: &str) -> Option<(&str, u64)> {
    let mut p = r.strip_prefix("pve:")?.splitn(2, ':');
    let kind = p.next()?;
    let id = p.next()?.parse().ok()?;
    matches!(kind, "qemu" | "lxc").then_some((kind, id))
}
pub fn parse_host_ref(r: &str) -> Option<&str> {
    r.strip_prefix("pve:node:")
}
/// `pve:sr:<storage>` -> (None, storage); `pve:sr:<node>:<storage>` -> (Some(node), storage)
pub fn parse_sr_ref(r: &str) -> Option<(Option<String>, String)> {
    let rest = r.strip_prefix("pve:sr:")?;
    Some(match rest.split_once(':') {
        Some((node, st)) => (Some(node.to_string()), st.to_string()),
        None => (None, rest.to_string()),
    })
}

fn sr_ref(storage: &str, node: &str, shared: bool) -> String {
    if shared {
        format!("pve:sr:{}", storage)
    } else {
        format!("pve:sr:{}:{}", node, storage)
    }
}

/// `pve:snap:<kind>:<vmid>:<name>`
pub fn snap_ref(vm_ref: &str, name: &str) -> String {
    format!("pve:snap:{}:{}", vm_ref.trim_start_matches("pve:"), name)
}

/// `pve:snap:qemu:100:before-update` -> ("pve:qemu:100", "before-update")
pub fn parse_snap_ref(r: &str) -> Option<(String, String)> {
    let mut p = r.strip_prefix("pve:snap:")?.splitn(3, ':');
    let (kind, vmid, name) = (p.next()?, p.next()?, p.next()?);
    let vref = format!("pve:{}:{}", kind, vmid);
    parse_vm_ref(&vref)?;
    (!name.is_empty()).then(|| (vref, name.to_string()))
}

/// Proxmox snapshot names: a letter, then letters, digits, '_' or '-' (max 40).
pub fn snapshot_name(label: &str) -> String {
    let mut n: String = label.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if !n.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        n.insert(0, 's');
    }
    n.truncate(40);
    n
}

/// Unix seconds -> "YYYY-MM-DD HH:MM:SS UTC"
pub fn fmt_unix(t: u64) -> String {
    if t == 0 {
        return String::new();
    }
    let days = (t / 86400) as i64;
    let secs = t % 86400;
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC", y, m, d, secs / 3600, (secs % 3600) / 60, secs % 60)
}

/// "32G", "512M", "1T", "1048576" (bytes) -> bytes
pub fn parse_size(x: &str) -> u64 {
    let x = x.trim();
    let (num, mul) = match x.chars().last() {
        Some('K') | Some('k') => (&x[..x.len() - 1], 1u64 << 10),
        Some('M') | Some('m') => (&x[..x.len() - 1], 1 << 20),
        Some('G') | Some('g') => (&x[..x.len() - 1], 1 << 30),
        Some('T') | Some('t') => (&x[..x.len() - 1], 1 << 40),
        _ => (x, 1),
    };
    num.parse::<f64>().map(|n| (n * mul as f64) as u64).unwrap_or(0)
}

/// "local-lvm:vm-100-disk-0,size=32G,ssd=1" -> ("local-lvm:vm-100-disk-0", {size: 32G, ...})
fn split_opts(v: &str) -> (String, HashMap<String, String>) {
    let mut it = v.split(',');
    let first = it.next().unwrap_or("").to_string();
    let mut m = HashMap::new();
    for kv in it {
        if let Some((k, v)) = kv.split_once('=') {
            m.insert(k.to_string(), v.to_string());
        }
    }
    // net0 = "virtio=AA:BB:..,bridge=vmbr0": the first item is also a key=value
    if let Some((k, v)) = first.split_once('=') {
        m.insert(k.to_string(), v.to_string());
    }
    (first, m)
}

/// Inputs of one refresh.
pub struct Inputs<'a> {
    /// The host the user connected to (fallback address of a standalone node)
    pub login_host: &'a str,
    pub cluster_status: &'a Value,
    pub resources: &'a Value,
    pub versions: &'a HashMap<String, String>,
    pub node_status: &'a HashMap<String, Value>,
    pub node_networks: &'a HashMap<String, Value>,
    /// VM ref -> guest configuration (`/nodes/<n>/<kind>/<vmid>/config`)
    pub vm_configs: &'a HashMap<String, Value>,
    pub tasks: &'a Value,
    /// VM ref -> `/nodes/<n>/<kind>/<vmid>/snapshot`
    pub snapshots: &'a HashMap<String, Value>,
    /// VM ref -> runtime interfaces (MAC, addresses) from the guest agent / LXC
    pub guest_net: &'a HashMap<String, Vec<GuestIface>>,
}

/// A guest interface as seen at runtime.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GuestIface {
    pub name: String,
    /// Upper case "AA:BB:..." ("" if unknown)
    pub mac: String,
    /// Addresses without prefix length
    pub ips: Vec<String>,
}

pub(crate) fn usable_ip(ip: &str) -> bool {
    !(ip.is_empty() || ip.starts_with("127.") || ip == "::1" || ip.starts_with("169.254.") || ip.to_ascii_lowercase().starts_with("fe80:"))
}

/// Version and distribution from the `agent/info` and `agent/get-osinfo` answers.
pub fn parse_agent_info(info: &Value, os: &Value) -> (String, String) {
    let inner = |v: &Value| v.get("result").cloned().unwrap_or_else(|| v.clone());
    (inner(info)["version"].as_str().unwrap_or("").trim().to_string(), crate::agents::distro_key(&inner(os)))
}

/// `agent/network-get-interfaces` answer (`{result: [...]}` or the list itself).
pub fn parse_agent_ifaces(v: &Value) -> Vec<GuestIface> {
    let list = v.get("result").unwrap_or(v);
    arr(list)
        .iter()
        .map(|i| GuestIface {
            name: s(i, "name"),
            mac: s(i, "hardware-address").to_ascii_uppercase(),
            ips: arr(i.get("ip-addresses").unwrap_or(&Value::Null))
                .iter()
                .map(|a| s(a, "ip-address"))
                .filter(|ip| usable_ip(ip))
                .collect(),
        })
        .filter(|i| i.name != "lo")
        .collect()
}

/// `lxc/<id>/interfaces` answer: `[{name, hwaddr, inet: "a.b.c.d/24", inet6}]`.
pub fn parse_lxc_ifaces(v: &Value) -> Vec<GuestIface> {
    arr(v)
        .iter()
        .map(|i| GuestIface {
            name: s(i, "name"),
            mac: s(i, "hwaddr").to_ascii_uppercase(),
            ips: ["inet", "inet6"]
                .iter()
                .flat_map(|k| s(i, k).split_whitespace().map(|a| a.split('/').next().unwrap_or("").to_string()).collect::<Vec<_>>())
                .filter(|ip| usable_ip(ip))
                .collect(),
        })
        .filter(|i| i.name != "lo")
        .collect()
}

pub fn build(inp: &Inputs) -> Records {
    let mut r = Records::default();

    // Cluster name and node addresses
    let mut cluster_name = String::new();
    let mut node_ip: HashMap<String, String> = HashMap::new();
    let mut local_node = String::new();
    for e in arr(inp.cluster_status) {
        match e.get("type").and_then(|t| t.as_str()) {
            Some("cluster") => cluster_name = s(e, "name"),
            Some("node") => {
                let n = s(e, "name");
                if u(e, "local") == 1 {
                    local_node = n.clone();
                }
                node_ip.insert(n, s(e, "ip"));
            }
            _ => {}
        }
    }

    let res = arr(inp.resources);
    let mut nodes: Vec<&Value> = res.iter().filter(|e| s(e, "type") == "node").collect();
    nodes.sort_by_key(|e| s(e, "node"));
    if local_node.is_empty() {
        local_node = nodes.first().map(|n| s(n, "node")).unwrap_or_default();
    }
    if cluster_name.is_empty() {
        cluster_name = local_node.clone();
    }

    for n in &nodes {
        let name = s(n, "node");
        let st = inp.node_status.get(&name);
        let cpuinfo = st.and_then(|s| s.get("cpuinfo"));
        let maxmem = u(n, "maxmem");
        let address = node_ip.get(&name).filter(|a| !a.is_empty()).cloned().unwrap_or_else(|| {
            if nodes.len() == 1 { inp.login_host.to_string() } else { String::new() }
        });
        r.hosts.push(HostRecord {
            opaque_ref: host_ref(&name),
            uuid: format!("pve-node-{}", name),
            name_label: name.clone(),
            name_description: if s(n, "status") == "online" { String::new() } else { "offline".into() },
            tags: Vec::new(),
            address,
            version: inp.versions.get(&name).map(|v| format!("Proxmox VE {}", v)).unwrap_or_else(|| "Proxmox VE".into()),
            is_master: name == local_node,
            enabled: s(n, "status") == "online",
            live: s(n, "status") == "online",
            cpu_count: u(n, "maxcpu") as u32,
            cpu_model: cpuinfo.map(|c| s(c, "model")).unwrap_or_default(),
            cpu_speed_mhz: cpuinfo.map(|c| f(c, "mhz") as u32).unwrap_or(0),
            memory_total_bytes: maxmem,
            memory_free_bytes: maxmem.saturating_sub(u(n, "mem")),
            cpu_usage_pct: (f(n, "cpu") * 100.0) as f32,
            // Host console tab = node shell (vncshell)
            dom0_ref: format!("pve:shell:{}", name),
            dom0_console_url: "pve:shell".into(),
        });
    }

    r.pool = Some(PoolRecord {
        opaque_ref: "pve:cluster".into(),
        uuid: format!("pve-cluster-{}", cluster_name),
        name_label: cluster_name,
        name_description: "Proxmox VE".into(),
        tags: Vec::new(),
        master_host_ref: host_ref(&local_node),
        default_sr_ref: String::new(),
        ha_enabled: false,
        ha_host_failures_to_tolerate: 0,
        ha_plan_exists_for: 0,
        ha_overcommitted: false,
        ha_statefiles: Vec::new(),
        backend: BACKEND.into(),
    });

    // Storage: one SR per shared storage, one per (node, storage) otherwise
    let mut sr_by_key: BTreeMap<String, SrRecord> = BTreeMap::new();
    let mut sr_lookup: HashMap<(String, String), String> = HashMap::new(); // (node, storage) -> SR ref
    for e in res.iter().filter(|e| s(e, "type") == "storage") {
        let name = s(e, "storage");
        let node = s(e, "node");
        let shared = u(e, "shared") == 1;
        let sref = sr_ref(&name, &node, shared);
        sr_lookup.insert((node.clone(), name.clone()), sref.clone());
        r.pbds.push(PbdRecord {
            opaque_ref: format!("pve:pbd:{}:{}", node, name),
            uuid: format!("pve-pbd-{}-{}", node, name),
            host_ref: host_ref(&node),
            sr_ref: sref.clone(),
            device_config: HashMap::new(),
            currently_attached: s(e, "status") == "available",
        });
        sr_by_key.entry(sref.clone()).or_insert_with(|| SrRecord {
            opaque_ref: sref.clone(),
            uuid: sref.replace(':', "-"),
            name_label: if shared { name.clone() } else { format!("{} ({})", name, node) },
            name_description: s(e, "content"),
            tags: Vec::new(),
            sr_type: s(e, "plugintype"),
            physical_size_bytes: u(e, "maxdisk"),
            physical_utilisation_bytes: u(e, "disk"),
            shared,
            location: String::new(),
        });
    }
    r.srs = sr_by_key.into_values().collect();

    // Guests
    let mut guests: Vec<&Value> = res.iter().filter(|e| matches!(s(e, "type").as_str(), "qemu" | "lxc")).collect();
    guests.sort_by_key(|e| u(e, "vmid"));
    for g in guests {
        let kind = s(g, "type");
        let vmid = u(g, "vmid");
        let vref = vm_ref(&kind, vmid);
        let running = s(g, "status") == "running";
        let name = s(g, "name");
        r.vms.push(VmRecord {
            opaque_ref: vref.clone(),
            uuid: format!("pve-{}-{}", kind, vmid),
            name_label: if name.is_empty() { format!("{} {}", kind, vmid) } else { name },
            name_description: guest_description(&kind, vmid, inp.vm_configs.get(&vref)),
            tags: guest_tags(g, inp.vm_configs.get(&vref)),
            power_state: if running { VmPowerState::Running } else { VmPowerState::Halted },
            vcpus: u(g, "maxcpu") as u32,
            memory_actual_bytes: if running { u(g, "mem") } else { 0 },
            memory_dynamic_min: u(g, "maxmem"),
            memory_dynamic_max: u(g, "maxmem"),
            memory_static_max: u(g, "maxmem"),
            os_name: os_name(&kind, inp.vm_configs.get(&vref)),
            ip_address: String::new(),
            host_ref: host_ref(&s(g, "node")),
            disk_size_bytes: u(g, "maxdisk"),
            cpu_usage_pct: (f(g, "cpu") * 100.0) as f32,
            uptime_seconds: if running { u(g, "uptime") } else { 0 },
            is_template: u(g, "template") == 1,
            is_default_template: false,
            ip_addresses: Vec::new(),
            agent: Default::default(),
            agent_distro: String::new(),
            vendor_device: false,
            console_url: String::new(),
            console_protocol: "pve".into(),
            ha_restart_priority: String::new(),
            ha_order: 0,
            ha_start_delay: 0,
        });
        if let Some(cfg) = inp.vm_configs.get(&vref) {
            guest_devices(&mut r, &vref, &kind, &s(g, "node"), cfg, &sr_lookup);
        }
    }

    // Snapshots ("current" is the live state; its parent is the current snapshot)
    let mut snap_vms: Vec<&String> = inp.snapshots.keys().collect();
    snap_vms.sort();
    for vref in snap_vms {
        let list = arr(&inp.snapshots[vref]);
        let current = list.iter().find(|e| s(e, "name") == "current").map(|e| s(e, "parent")).unwrap_or_default();
        for e in list.iter().filter(|e| s(e, "name") != "current") {
            let name = s(e, "name");
            let parent = s(e, "parent");
            r.snapshots.push(SnapshotRecord {
                opaque_ref: snap_ref(vref, &name),
                uuid: format!("pve-snap-{}-{}", vref.replace(':', "-"), name),
                name_label: name.clone(),
                name_description: s(e, "description").trim().to_string(),
                vm_ref: vref.clone(),
                snapshot_time: fmt_unix(u(e, "snaptime")),
                snapshot_type: if u(e, "vmstate") == 1 { SnapshotType::DiskAndMemory } else { SnapshotType::DiskOnly },
                size_bytes: 0,
                is_current: name == current,
                parent_snapshot_ref: (!parent.is_empty()).then(|| snap_ref(vref, &parent)),
            });
        }
    }

    // Runtime addresses (guest agent / LXC): on the NIC with the same MAC, and the VM's main IPv4
    for vm in r.vms.iter_mut() {
        let Some(ifaces) = inp.guest_net.get(&vm.opaque_ref) else { continue };
        for vif in r.vifs.iter_mut().filter(|f| f.vm_ref == vm.opaque_ref) {
            if let Some(i) = ifaces.iter().find(|i| !i.mac.is_empty() && i.mac.eq_ignore_ascii_case(&vif.mac)) {
                if !i.ips.is_empty() {
                    vif.ip_address = i.ips.join(", ");
                }
            }
        }
        let on_vifs: Vec<String> = r.vifs.iter().filter(|f| f.vm_ref == vm.opaque_ref).map(|f| f.mac.to_ascii_uppercase()).collect();
        let ipv4 = |i: &&GuestIface| i.ips.iter().find(|ip| ip.contains('.')).cloned();
        // prefer an interface that is one of the VM's NICs (not docker0, tun, ...)
        if let Some(ip) = ifaces.iter().filter(|i| on_vifs.contains(&i.mac)).find_map(|i| ipv4(&i)).or_else(|| ifaces.iter().find_map(|i| ipv4(&i))) {
            vm.ip_address = ip;
        }
        // All IPv4 of the VM's own NICs (or of every interface when none matches)
        let own: Vec<&GuestIface> = ifaces.iter().filter(|i| on_vifs.contains(&i.mac)).collect();
        let pool: Vec<&GuestIface> = if own.is_empty() { ifaces.iter().collect() } else { own };
        vm.ip_addresses = pool.iter().flat_map(|i| i.ips.iter().filter(|ip| ip.contains('.')).cloned()).collect();
    }

    // Containers with a static address and no runtime data: show the configured one
    for vm in r.vms.iter_mut().filter(|v| v.opaque_ref.starts_with("pve:lxc:") && v.ip_address.is_empty()) {
        if let Some(ip) = r
            .vifs
            .iter()
            .filter(|f| f.vm_ref == vm.opaque_ref)
            .map(|f| f.ip_address.split('/').next().unwrap_or("").to_string())
            .find(|ip| !ip.is_empty() && ip != "dhcp" && ip != "manual")
        {
            vm.ip_address = ip;
        }
    }

    // Networks (bridges) and physical interfaces
    let mut net_by_name: BTreeMap<String, NetworkRecord> = BTreeMap::new();
    let mut nodes_sorted: Vec<&String> = inp.node_networks.keys().collect();
    nodes_sorted.sort();
    for node in nodes_sorted {
        let ifaces = arr(&inp.node_networks[node]);
        let mut port_bridge: HashMap<String, String> = HashMap::new();
        for i in ifaces {
            let t = s(i, "type");
            if t == "bridge" || t == "OVSBridge" {
                let br = s(i, "iface");
                for p in s(i, "bridge_ports").split_whitespace() {
                    port_bridge.insert(p.to_string(), br.clone());
                }
                net_by_name.entry(br.clone()).or_insert_with(|| NetworkRecord {
                    opaque_ref: format!("pve:net:{}", br),
                    uuid: format!("pve-net-{}", br),
                    name_label: br.clone(),
                    name_description: s(i, "comments").trim().to_string(),
                    tags: Vec::new(),
                    bridge: br.clone(),
                    mtu: u(i, "mtu").max(1500) as u32,
                });
            }
        }
        for i in ifaces {
            let t = s(i, "type");
            if !matches!(t.as_str(), "eth" | "bond" | "vlan" | "bridge" | "OVSBridge") {
                continue;
            }
            let iface = s(i, "iface");
            let network = if t == "bridge" || t == "OVSBridge" { Some(iface.clone()) } else { port_bridge.get(&iface).cloned() };
            r.pifs.push(PifRecord {
                opaque_ref: format!("pve:pif:{}:{}", node, iface),
                uuid: format!("pve-pif-{}-{}", node, iface),
                device: iface.clone(),
                mac: String::new(),
                ip: s(i, "address"),
                netmask: s(i, "netmask"),
                gateway: s(i, "gateway"),
                dns: String::new(),
                carrier: u(i, "active") == 1,
                speed_mbps: 0,
                duplex: true,
                mtu: u(i, "mtu").max(1500) as u32,
                vlan: i.get("vlan-id").and_then(|v| v.as_str().and_then(|x| x.parse().ok()).or(v.as_i64().map(|n| n as i32))).unwrap_or(-1),
                management: !s(i, "gateway").is_empty(),
                host_ref: host_ref(node),
                network_ref: network.map(|n| format!("pve:net:{}", n)).unwrap_or_default(),
            });
        }
    }
    r.networks = net_by_name.into_values().collect();

    // Running tasks
    for t in arr(inp.tasks) {
        if t.get("endtime").is_some() && !t.get("endtime").map(|v| v.is_null()).unwrap_or(true) {
            continue;
        }
        let upid = s(t, "upid");
        let what = s(t, "type");
        let id = s(t, "id");
        r.tasks.push(TaskRecord {
            opaque_ref: upid,
            name_label: if id.is_empty() { what } else { format!("{} {}", what, id) },
            name_description: format!("{} on {}", s(t, "user"), s(t, "node")),
            status: TaskStatus::Pending,
            progress: 0.0,
            created: s(t, "starttime"),
            eta_seconds: 0,
        });
    }
    r
}

/// Guest description: the `description` of its configuration, else "QEMU VM 100" / "LXC container 101".
fn guest_description(kind: &str, vmid: u64, cfg: Option<&Value>) -> String {
    let d = cfg.and_then(|c| c.get("description")).and_then(|v| v.as_str()).unwrap_or("").trim();
    if d.is_empty() {
        format!("{} {}", if kind == "lxc" { "LXC container" } else { "QEMU VM" }, vmid)
    } else {
        d.to_string()
    }
}

/// Guest tags: `tags` of /cluster/resources, else of the configuration (separator `;`).
fn guest_tags(res: &Value, cfg: Option<&Value>) -> Vec<String> {
    let t = s(res, "tags");
    let t = if t.is_empty() { cfg.and_then(|c| c.get("tags")).and_then(|v| v.as_str()).unwrap_or("").to_string() } else { t };
    super::admin::parse_tags(&t)
}

/// Sample two-node cluster for `--demo-pve` screenshots (same path as live data).
#[cfg(test)]
pub fn demo_records() -> Records {
    use serde_json::json;
    let status = json!([
        {"type":"cluster","name":"pve-lab","nodes":2},
        {"type":"node","name":"pve1","ip":"192.0.2.11","local":1,"online":1},
        {"type":"node","name":"pve2","ip":"192.0.2.12","local":0,"online":1}
    ]);
    let resources = json!([
        {"type":"node","node":"pve1","status":"online","cpu":0.18,"maxcpu":16,"mem":41_000_000_000u64,"maxmem":128_000_000_000u64,"uptime":864000},
        {"type":"node","node":"pve2","status":"online","cpu":0.07,"maxcpu":16,"mem":22_000_000_000u64,"maxmem":128_000_000_000u64,"uptime":864000},
        {"type":"qemu","vmid":100,"name":"dc01","node":"pve1","status":"running","cpu":0.04,"maxcpu":4,"mem":5_000_000_000u64,"maxmem":8_589_934_592u64,"maxdisk":85_899_345_920u64,"uptime":3600},
        {"type":"qemu","vmid":101,"name":"sql01","node":"pve1","status":"running","cpu":0.31,"maxcpu":8,"mem":14_000_000_000u64,"maxmem":17_179_869_184u64,"maxdisk":214_748_364_800u64,"uptime":7200},
        {"type":"qemu","vmid":102,"name":"web01","node":"pve2","status":"stopped","maxcpu":2,"maxmem":4_294_967_296u64,"maxdisk":34_359_738_368u64},
        {"type":"lxc","vmid":200,"name":"dns1","node":"pve2","status":"running","cpu":0.01,"maxcpu":1,"mem":120_000_000u64,"maxmem":536_870_912u64,"maxdisk":8_589_934_592u64,"uptime":99000},
        {"type":"qemu","vmid":9000,"name":"debian-12-template","node":"pve1","status":"stopped","maxcpu":2,"maxmem":2_147_483_648u64,"maxdisk":10_737_418_240u64,"template":1},
        {"type":"storage","storage":"local-lvm","node":"pve1","shared":0,"status":"available","plugintype":"lvmthin","content":"images,rootdir","disk":300_000_000_000u64,"maxdisk":900_000_000_000u64},
        {"type":"storage","storage":"local-lvm","node":"pve2","shared":0,"status":"available","plugintype":"lvmthin","content":"images,rootdir","disk":120_000_000_000u64,"maxdisk":900_000_000_000u64},
        {"type":"storage","storage":"nfs-iso","node":"pve1","shared":1,"status":"available","plugintype":"nfs","content":"iso,vztmpl,backup","disk":1_200_000_000_000u64,"maxdisk":4_000_000_000_000u64},
        {"type":"storage","storage":"nfs-iso","node":"pve2","shared":1,"status":"available","plugintype":"nfs","content":"iso,vztmpl,backup","disk":1_200_000_000_000u64,"maxdisk":4_000_000_000_000u64},
        {"type":"storage","storage":"pbs-main","node":"pve1","shared":1,"status":"available","plugintype":"pbs","content":"backup","disk":3_100_000_000_000u64,"maxdisk":8_000_000_000_000u64},
        {"type":"storage","storage":"pbs-main","node":"pve2","shared":1,"status":"available","plugintype":"pbs","content":"backup","disk":3_100_000_000_000u64,"maxdisk":8_000_000_000_000u64}
    ]);
    let mut versions = HashMap::new();
    versions.insert("pve1".to_string(), "8.2.7".to_string());
    versions.insert("pve2".to_string(), "8.2.7".to_string());
    let mut node_status = HashMap::new();
    for n in ["pve1", "pve2"] {
        node_status.insert(n.to_string(), json!({"cpuinfo":{"model":"Intel(R) Xeon(R) Silver 4314 CPU @ 2.40GHz","mhz":"2400.000"}}));
    }
    let mut nets = HashMap::new();
    for (n, ip) in [("pve1", "192.0.2.11"), ("pve2", "192.0.2.12")] {
        nets.insert(n.to_string(), json!([
            {"iface":"vmbr0","type":"bridge","bridge_ports":"eno1","address":ip,"netmask":"24","gateway":"192.0.2.1","active":1},
            {"iface":"vmbr1","type":"bridge","bridge_ports":"eno2","active":1,"comments":"storage"},
            {"iface":"eno1","type":"eth","active":1},
            {"iface":"eno2","type":"eth","active":1}
        ]));
    }
    let mut cfgs = HashMap::new();
    cfgs.insert("pve:qemu:100".to_string(), json!({"ostype":"win11","boot":"order=scsi0","scsi0":"local-lvm:vm-100-disk-0,size=80G","ide2":"nfs-iso:iso/virtio-win.iso,media=cdrom","net0":"virtio=BC:24:11:AA:00:01,bridge=vmbr0"}));
    cfgs.insert("pve:qemu:101".to_string(), json!({"ostype":"win10","boot":"order=scsi0","scsi0":"local-lvm:vm-101-disk-0,size=200G","net0":"virtio=BC:24:11:AA:00:02,bridge=vmbr0","net1":"virtio=BC:24:11:AA:00:03,bridge=vmbr1"}));
    cfgs.insert("pve:lxc:200".to_string(), json!({"ostype":"debian","rootfs":"local-lvm:vm-200-disk-0,size=8G","net0":"name=eth0,bridge=vmbr0,hwaddr=BC:24:11:BB:00:01,ip=192.0.2.53/24"}));
    let tasks = json!([{"upid":"UPID:pve1:0001","type":"vzdump","id":"101","user":"root@pam","node":"pve1","starttime":1}]);
    let mut guest_net = HashMap::new();
    guest_net.insert(
        "pve:qemu:101".to_string(),
        parse_agent_ifaces(&json!({"result": [
            {"name": "lo", "hardware-address": "00:00:00:00:00:00", "ip-addresses": [{"ip-address": "127.0.0.1"}]},
            {"name": "Ethernet", "hardware-address": "bc:24:11:aa:00:02", "ip-addresses": [{"ip-address": "fe80::1"}, {"ip-address": "192.0.2.21"}]},
            {"name": "Ethernet 2", "hardware-address": "bc:24:11:aa:00:03", "ip-addresses": [{"ip-address": "10.10.0.21"}]}
        ]})),
    );
    let mut snaps = HashMap::new();
    snaps.insert("pve:qemu:101".to_string(), json!([
        {"name":"before_update","description":"before SQL CU","snaptime":1764000000u64,"vmstate":0},
        {"name":"after_update","parent":"before_update","snaptime":1764086400u64,"vmstate":1},
        {"name":"current","parent":"after_update","description":"You are here!"}
    ]));
    build(&Inputs {
        login_host: "192.0.2.11",
        cluster_status: &status,
        resources: &resources,
        versions: &versions,
        node_status: &node_status,
        node_networks: &nets,
        vm_configs: &cfgs,
        tasks: &tasks,
        snapshots: &snaps,
        guest_net: &guest_net,
    })
}

fn os_name(kind: &str, cfg: Option<&Value>) -> String {
    let ostype = cfg.map(|c| s(c, "ostype")).unwrap_or_default();
    let pretty = match ostype.as_str() {
        "win11" => "Microsoft Windows 11 / Server 2022+",
        "win10" => "Microsoft Windows 10 / Server 2016-2019",
        "win8" => "Microsoft Windows 8 / Server 2012",
        "win7" => "Microsoft Windows 7 / Server 2008 R2",
        "l26" => "Linux (kernel 2.6+)",
        "debian" => "Debian",
        "ubuntu" => "Ubuntu",
        "centos" => "CentOS",
        "alpine" => "Alpine Linux",
        "archlinux" => "Arch Linux",
        "fedora" => "Fedora",
        "" => "",
        other => other,
    };
    match (kind, pretty) {
        ("lxc", "") => "LXC container".into(),
        ("lxc", p) => format!("LXC container ({})", p),
        (_, "") => "Unknown (no ostype set)".into(),
        (_, p) => p.into(),
    }
}

const DISK_KEYS: [&str; 6] = ["scsi", "virtio", "sata", "ide", "rootfs", "mp"];

fn guest_devices(r: &mut Records, vref: &str, kind: &str, node: &str, cfg: &Value, sr_lookup: &HashMap<(String, String), String>) {
    let Some(map) = cfg.as_object() else { return };
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    for k in keys {
        let val = map[k].as_str().unwrap_or("");
        let base = k.trim_end_matches(|c: char| c.is_ascii_digit());
        let is_disk = DISK_KEYS.contains(&base) && (k == "rootfs" || k.len() > base.len());
        if is_disk {
            let (vol, opts) = split_opts(val);
            let cdrom = opts.get("media").map(|m| m == "cdrom").unwrap_or(false);
            let (storage, volname) = vol.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
            let empty = vol == "none" || vol.is_empty();
            let vdi_ref = if empty { String::new() } else { format!("pve:vdi:{}:{}", vref, k) };
            if !empty {
                r.vdis.push(VdiRecord {
                    opaque_ref: vdi_ref.clone(),
                    uuid: format!("pve-vdi-{}-{}", vref.replace(':', "-"), k),
                    name_label: if volname.is_empty() { vol.clone() } else { volname.clone() },
                    name_description: k.clone(),
                    sr_ref: sr_lookup.get(&(node.to_string(), storage.clone())).cloned().unwrap_or_default(),
                    virtual_size_bytes: opts.get("size").map(|s| parse_size(s)).unwrap_or(0),
                    physical_utilisation_bytes: 0,
                    vdi_type: if cdrom { "iso".into() } else { "user".into() },
                    read_only: cdrom,
                    sharable: false,
                    is_a_snapshot: false,
                    location: vol.clone(),
                });
            }
            r.vbds.push(VbdRecord {
                opaque_ref: format!("pve:vbd:{}:{}", vref, k),
                uuid: format!("pve-vbd-{}-{}", vref.replace(':', "-"), k),
                vm_ref: vref.to_string(),
                vdi_ref,
                userdevice: k.clone(),
                device: k.clone(),
                bootable: cfg.get("boot").and_then(|b| b.as_str()).map(|b| b.contains(k.as_str())).unwrap_or(k == "rootfs"),
                mode: if cdrom { "RO".into() } else { "RW".into() },
                vbd_type: if cdrom { "CD".into() } else { "Disk".into() },
                currently_attached: true,
                empty,
                qos_rate: String::new(),
            });
        } else if base == "net" && k.len() > 3 {
            let (_, opts) = split_opts(val);
            let mac = if kind == "lxc" {
                opts.get("hwaddr").cloned().unwrap_or_default()
            } else {
                ["virtio", "e1000", "e1000e", "rtl8139", "vmxnet3"].iter().find_map(|m| opts.get(*m).cloned()).unwrap_or_default()
            };
            let bridge = opts.get("bridge").cloned().unwrap_or_default();
            r.vifs.push(VifRecord {
                opaque_ref: format!("pve:vif:{}:{}", vref, k),
                uuid: format!("pve-vif-{}-{}", vref.replace(':', "-"), k),
                device: k.trim_start_matches("net").to_string(),
                mac,
                mtu: opts.get("mtu").and_then(|m| m.parse().ok()).unwrap_or(1500),
                currently_attached: opts.get("link_down").map(|v| v != "1").unwrap_or(true),
                ip_address: opts.get("ip").cloned().unwrap_or_default(),
                qos_rate: opts.get("rate").cloned().unwrap_or_default(),
                vm_ref: vref.to_string(),
                network_ref: if bridge.is_empty() { String::new() } else { format!("pve:net:{}", bridge) },
                vlan: opts.get("tag").and_then(|t| t.parse().ok()).unwrap_or(0),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_info() {
        let os = serde_json::json!({"result": {"id": "debian", "version-id": "12", "version": "12 (bookworm)"}});
        assert_eq!(parse_agent_info(&serde_json::json!({"result": {"version": "7.2.22"}}), &os), ("7.2.22".to_string(), "debian:12".to_string()));
        assert_eq!(parse_agent_info(&Value::Null, &Value::Null), (String::new(), String::new()));
    }

    #[test]
    fn guest_tags_and_description() {
        let cfg = serde_json::json!({"description": "  ERP database\n", "tags": "old"});
        assert_eq!(guest_description("qemu", 100, Some(&cfg)), "ERP database");
        assert_eq!(guest_description("lxc", 101, None), "LXC container 101");
        // /cluster/resources wins over the configuration
        assert_eq!(guest_tags(&serde_json::json!({"tags": "prod;Web"}), Some(&cfg)), vec!["prod", "web"]);
        assert_eq!(guest_tags(&serde_json::json!({}), Some(&cfg)), vec!["old"]);
        assert!(guest_tags(&serde_json::json!({}), None).is_empty());
    }
    use serde_json::json;

    #[test]
    fn snapshots_and_names() {
        let d = demo_records();
        assert_eq!(d.snapshots.len(), 2);
        let cur = d.snapshots.iter().find(|s| s.is_current).unwrap();
        assert_eq!(cur.name_label, "after_update");
        assert_eq!(cur.parent_snapshot_ref.as_deref(), Some("pve:snap:qemu:101:before_update"));
        assert_eq!(cur.snapshot_type, SnapshotType::DiskAndMemory);
        assert_eq!(parse_snap_ref("pve:snap:qemu:101:before_update"), Some(("pve:qemu:101".into(), "before_update".into())));
        assert_eq!(snapshot_name("Pre-revert backup 2026-11-25 10:00"), "Pre-revert_backup_2026-11-25_10_00");
        assert_eq!(snapshot_name("1st"), "s1st");
        assert_eq!(fmt_unix(1764000000), "2025-11-24 16:00:00 UTC");
    }

    #[test]
    fn runtime_ips_by_mac() {
        let d = demo_records();
        let vm = d.vms.iter().find(|v| v.opaque_ref == "pve:qemu:101").unwrap();
        assert_eq!(vm.ip_address, "192.0.2.21");
        let nics: Vec<&str> = d.vifs.iter().filter(|f| f.vm_ref == "pve:qemu:101").map(|f| f.ip_address.as_str()).collect();
        assert_eq!(nics, ["192.0.2.21", "10.10.0.21"]);
        let lxc = parse_lxc_ifaces(&serde_json::json!([
            {"name": "lo", "hwaddr": "00:00:00:00:00:00", "inet": "127.0.0.1/8"},
            {"name": "eth0", "hwaddr": "bc:24:11:bb:00:01", "inet": "192.0.2.53/24", "inet6": "fe80::be24:11ff:febb:1/64"}
        ]));
        assert_eq!(lxc, vec![GuestIface { name: "eth0".into(), mac: "BC:24:11:BB:00:01".into(), ips: vec!["192.0.2.53".into()] }]);
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("32G"), 32 << 30);
        assert_eq!(parse_size("512M"), 512 << 20);
        assert_eq!(parse_size("1.5T"), (1.5 * (1u64 << 40) as f64) as u64);
        assert_eq!(parse_size("4096"), 4096);
    }

    #[test]
    fn refs() {
        assert_eq!(parse_vm_ref("pve:qemu:100"), Some(("qemu", 100)));
        assert_eq!(parse_vm_ref("pve:lxc:7"), Some(("lxc", 7)));
        assert_eq!(parse_vm_ref("OpaqueRef:abc"), None);
        assert_eq!(parse_host_ref("pve:node:pve1"), Some("pve1"));
    }

    #[test]
    fn cluster_maps_to_model() {
        let status = json!([
            {"type":"cluster","name":"lab","nodes":2},
            {"type":"node","name":"pve1","ip":"10.0.0.11","local":1,"online":1},
            {"type":"node","name":"pve2","ip":"10.0.0.12","local":0,"online":1}
        ]);
        let resources = json!([
            {"type":"node","node":"pve2","status":"online","cpu":0.5,"maxcpu":8,"mem":4,"maxmem":16},
            {"type":"node","node":"pve1","status":"online","cpu":0.1,"maxcpu":4,"mem":2,"maxmem":8},
            {"type":"qemu","vmid":100,"name":"web","node":"pve1","status":"running","cpu":0.25,"maxcpu":2,"mem":1024,"maxmem":2048,"maxdisk":10,"uptime":60,"template":0},
            {"type":"lxc","vmid":101,"name":"ct","node":"pve2","status":"stopped","maxcpu":1,"maxmem":512,"maxdisk":8},
            {"type":"storage","storage":"local-lvm","node":"pve1","shared":0,"status":"available","plugintype":"lvmthin","disk":5,"maxdisk":100},
            {"type":"storage","storage":"local-lvm","node":"pve2","shared":0,"status":"available","plugintype":"lvmthin","disk":5,"maxdisk":100},
            {"type":"storage","storage":"ceph","node":"pve1","shared":1,"status":"available","plugintype":"rbd","disk":1,"maxdisk":9},
            {"type":"storage","storage":"ceph","node":"pve2","shared":1,"status":"available","plugintype":"rbd","disk":1,"maxdisk":9}
        ]);
        let mut cfgs = HashMap::new();
        cfgs.insert("pve:qemu:100".to_string(), json!({
            "ostype":"l26","boot":"order=scsi0;ide2",
            "scsi0":"local-lvm:vm-100-disk-0,size=32G","ide2":"none,media=cdrom",
            "net0":"virtio=BC:24:11:00:00:01,bridge=vmbr0,firewall=1"
        }));
        let mut nets = HashMap::new();
        nets.insert("pve1".to_string(), json!([
            {"iface":"vmbr0","type":"bridge","bridge_ports":"eno1","address":"10.0.0.11","netmask":"24","gateway":"10.0.0.1","active":1},
            {"iface":"eno1","type":"eth","active":1},
            {"iface":"lo","type":"loopback"}
        ]));
        let tasks = json!([
            {"upid":"UPID:pve1:1","type":"vzdump","id":"100","user":"root@pam","node":"pve1","starttime":1},
            {"upid":"UPID:pve1:2","type":"qmstart","id":"100","node":"pve1","starttime":1,"endtime":2,"status":"OK"}
        ]);
        let empty: HashMap<String, String> = HashMap::new();
        let no_status: HashMap<String, Value> = HashMap::new();
        let r = build(&Inputs {
            login_host: "10.0.0.11",
            cluster_status: &status,
            resources: &resources,
            versions: &empty,
            node_status: &no_status,
            node_networks: &nets,
            vm_configs: &cfgs,
            tasks: &tasks,
            snapshots: &HashMap::new(),
            guest_net: &HashMap::new(),
        });
        let pool = r.pool.unwrap();
        assert_eq!(pool.name_label, "lab");
        assert_eq!(pool.backend, BACKEND);
        assert_eq!(pool.master_host_ref, "pve:node:pve1");
        assert_eq!(r.hosts.iter().map(|h| h.name_label.as_str()).collect::<Vec<_>>(), ["pve1", "pve2"]);
        assert_eq!(r.hosts[1].address, "10.0.0.12");
        assert_eq!(r.vms.len(), 2);
        assert_eq!(r.vms[0].power_state, VmPowerState::Running);
        assert!((r.vms[0].cpu_usage_pct - 25.0).abs() < 1e-3);
        assert_eq!(r.vms[0].os_name, "Linux (kernel 2.6+)");
        assert_eq!(r.vms[1].os_name, "LXC container");
        let demo = demo_records();
        assert_eq!(demo.vms.iter().find(|v| v.opaque_ref == "pve:lxc:200").unwrap().ip_address, "192.0.2.53");
        // local storage per node, shared storage once
        assert_eq!(r.srs.len(), 3);
        assert_eq!(r.pbds.len(), 4);
        // disks and NICs of the VM
        assert_eq!(r.vbds.len(), 2);
        let disk = r.vdis.iter().find(|d| d.name_label == "vm-100-disk-0").unwrap();
        assert_eq!(disk.virtual_size_bytes, 32 << 30);
        assert_eq!(disk.sr_ref, "pve:sr:pve1:local-lvm");
        assert!(r.vbds.iter().any(|b| b.vbd_type == "CD" && b.empty));
        assert_eq!(r.vifs[0].mac, "BC:24:11:00:00:01");
        assert_eq!(r.vifs[0].network_ref, "pve:net:vmbr0");
        assert_eq!(r.networks.len(), 1);
        assert_eq!(r.pifs.iter().find(|p| p.device == "eno1").unwrap().network_ref, "pve:net:vmbr0");
        // only the running task
        assert_eq!(r.tasks.len(), 1);
        assert_eq!(r.tasks[0].name_label, "vzdump 100");
    }
}
