//! Proxmox node and storage administration: physical disks (SMART, ZFS,
//! LVM), DNS / time / hosts / subscription, network interfaces, bulk
//! start / stop / migrate, ACME certificates, task logs, storage content,
//! appliance templates, pruning and storage definitions.

use super::admin::{arr, flag, num, st, Call, Method, Query};
use super::api::enc;
use serde_json::Value;

fn np(node: &str) -> String {
    format!("/nodes/{}", enc(node))
}

// ---------------------------------------------------------------- disks

pub fn q_disks(node: &str) -> Query {
    Query { key: format!("disks:{}", node), path: format!("{}/disks/list", np(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Disk {
    pub dev: String,
    pub model: String,
    pub serial: String,
    pub size: u64,
    /// hdd / ssd / nvme / usb
    pub kind: String,
    /// PASSED / OK / FAILED / UNKNOWN
    pub health: String,
    /// SSD wear left in % (None = not reported)
    pub wearout: Option<u64>,
    /// "" = unused, otherwise LVM / ZFS / partitions / mounted ...
    pub used: String,
}

pub fn parse_disks(v: &Value) -> Vec<Disk> {
    let mut out: Vec<Disk> = arr(v)
        .iter()
        .map(|e| Disk {
            dev: st(e, "devpath"),
            model: st(e, "model"),
            serial: st(e, "serial"),
            size: num(e, "size"),
            kind: st(e, "type"),
            health: st(e, "health"),
            wearout: match e.get("wearout") {
                Some(Value::Number(n)) => n.as_u64(),
                _ => None,
            },
            used: st(e, "used"),
        })
        .filter(|d| !d.dev.is_empty())
        .collect();
    out.sort_by(|a, b| a.dev.cmp(&b.dev));
    out
}

pub fn q_smart(node: &str, dev: &str) -> Query {
    Query { key: format!("smart:{}:{}", node, dev), path: format!("{}/disks/smart?disk={}", np(node), enc(dev)) }
}

/// SMART answer as text lines (ATA attributes table or the NVMe text).
pub fn parse_smart(v: &Value) -> (String, Vec<String>) {
    let health = st(v, "health");
    let mut lines = Vec::new();
    if let Some(t) = v.get("text").and_then(|t| t.as_str()) {
        lines.extend(t.lines().map(String::from));
    }
    for a in arr(v.get("attributes").unwrap_or(&Value::Null)) {
        lines.push(format!("{:>3} {:<28} value {:>4}  worst {:>4}  thresh {:>4}  raw {}", st(a, "id"), st(a, "name"), st(a, "value"), st(a, "worst"), st(a, "threshold"), st(a, "raw")));
    }
    (health, lines)
}

pub fn q_zfs(node: &str) -> Query {
    Query { key: format!("zfs:{}", node), path: format!("{}/disks/zfs", np(node)) }
}

pub fn q_lvm(node: &str) -> Query {
    Query { key: format!("lvm:{}", node), path: format!("{}/disks/lvm", np(node)) }
}

pub fn q_lvmthin(node: &str) -> Query {
    Query { key: format!("lvmthin:{}", node), path: format!("{}/disks/lvmthin", np(node)) }
}

/// One line per pool / volume group / thin pool: (name, kind, size, used or free text, health)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pool {
    pub name: String,
    pub kind: String,
    pub size: u64,
    pub used: u64,
    pub health: String,
}

pub fn parse_zfs(v: &Value) -> Vec<Pool> {
    arr(v).iter().map(|e| Pool { name: st(e, "name"), kind: "ZFS".into(), size: num(e, "size"), used: num(e, "alloc"), health: st(e, "health") }).collect()
}

pub fn parse_lvm(v: &Value) -> Vec<Pool> {
    arr(v.get("children").unwrap_or(&Value::Null))
        .iter()
        .map(|e| Pool { name: st(e, "name"), kind: "LVM VG".into(), size: num(e, "size"), used: num(e, "size").saturating_sub(num(e, "free")), health: String::new() })
        .collect()
}

pub fn parse_lvmthin(v: &Value) -> Vec<Pool> {
    arr(v).iter().map(|e| Pool { name: format!("{}/{}", st(e, "vg"), st(e, "lv")), kind: "LVM-thin".into(), size: num(e, "lv_size"), used: num(e, "used"), health: String::new() }).collect()
}

fn valid_dev(dev: &str) -> bool {
    dev.starts_with("/dev/") && dev[5..].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | ':'))
}

/// Erase the partition table and signatures of an unused disk.
pub fn wipe_disk(node: &str, d: &Disk) -> Result<Call, String> {
    if !valid_dev(&d.dev) {
        return Err("invalid device".into());
    }
    if !d.used.is_empty() && d.used != "partitions" {
        return Err(format!("{} is in use ({})", d.dev, d.used));
    }
    Ok(Call::new(format!("Wipe {} on {}", d.dev, node), Method::Put, format!("{}/disks/wipedisk", np(node)), vec![("disk", d.dev.clone())]).then(q_disks(node)))
}

pub fn init_gpt(node: &str, d: &Disk) -> Result<Call, String> {
    if !valid_dev(&d.dev) || !d.used.is_empty() {
        return Err("only an unused disk can get a new GPT".into());
    }
    Ok(Call::new(format!("GPT on {}", d.dev), Method::Post, format!("{}/disks/initgpt", np(node)), vec![("disk", d.dev.clone())]).then(q_disks(node)))
}

fn valid_pool_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

pub const RAID_LEVELS: [(&str, usize); 6] = [("single", 1), ("mirror", 2), ("raid10", 4), ("raidz", 3), ("raidz2", 4), ("raidz3", 5)];

/// New ZFS pool on unused disks (also added as a storage when `add_storage`).
pub fn create_zfs(node: &str, name: &str, raid: &str, devices: &[String], compression: &str, add_storage: bool) -> Result<Call, String> {
    if !valid_pool_name(name) {
        return Err("pool name: a letter, then letters, digits, - or _".into());
    }
    let min = RAID_LEVELS.iter().find(|(r, _)| *r == raid).map(|(_, m)| *m).ok_or("unknown RAID level")?;
    if devices.len() < min {
        return Err(format!("{} needs at least {} disks", raid, min));
    }
    if raid == "raid10" && !devices.len().is_multiple_of(2) {
        return Err("raid10 needs an even number of disks".into());
    }
    if devices.iter().any(|d| !valid_dev(d)) {
        return Err("invalid device".into());
    }
    Ok(Call::new(
        format!("ZFS pool {} on {}", name, node),
        Method::Post,
        format!("{}/disks/zfs", np(node)),
        vec![
            ("name", name.to_string()),
            ("raidlevel", raid.to_string()),
            ("devices", devices.join(",")),
            ("compression", if compression.is_empty() { "on".into() } else { compression.to_string() }),
            ("ashift", "12".into()),
            ("add_storage", if add_storage { "1" } else { "0" }.into()),
        ],
    )
    .timeout(3600)
    .then(q_zfs(node)))
}

pub fn create_lvmthin(node: &str, name: &str, device: &str, add_storage: bool) -> Result<Call, String> {
    if !valid_pool_name(name) {
        return Err("name: a letter, then letters, digits, - or _".into());
    }
    if !valid_dev(device) {
        return Err("choose an unused disk".into());
    }
    Ok(Call::new(
        format!("LVM-thin {} on {}", name, node),
        Method::Post,
        format!("{}/disks/lvmthin", np(node)),
        vec![("name", name.to_string()), ("device", device.to_string()), ("add_storage", if add_storage { "1" } else { "0" }.into())],
    )
    .timeout(3600)
    .then(q_lvmthin(node)))
}

// ---------------------------------------------------------------- system

pub fn q_dns(node: &str) -> Query {
    Query { key: format!("dns:{}", node), path: format!("{}/dns", np(node)) }
}
pub fn q_time(node: &str) -> Query {
    Query { key: format!("time:{}", node), path: format!("{}/time", np(node)) }
}
pub fn q_hosts(node: &str) -> Query {
    Query { key: format!("hosts:{}", node), path: format!("{}/hosts", np(node)) }
}
pub fn q_subscription(node: &str) -> Query {
    Query { key: format!("sub:{}", node), path: format!("{}/subscription", np(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dns {
    pub search: String,
    pub servers: [String; 3],
}

pub fn parse_dns(v: &Value) -> Dns {
    Dns { search: st(v, "search"), servers: [st(v, "dns1"), st(v, "dns2"), st(v, "dns3")] }
}

pub fn set_dns(node: &str, d: &Dns) -> Result<Call, String> {
    if d.search.trim().is_empty() {
        return Err("the search domain is required".into());
    }
    let mut p: Vec<(&str, String)> = vec![("search", d.search.trim().to_string())];
    let mut del = Vec::new();
    for (k, v) in ["dns1", "dns2", "dns3"].iter().zip(d.servers.iter()) {
        let v = v.trim();
        if v.is_empty() {
            del.push(*k);
        } else if v.parse::<std::net::IpAddr>().is_err() {
            return Err(format!("'{}' is not an IP address", v));
        } else {
            p.push((k, v.to_string()));
        }
    }
    if d.servers.iter().all(|s| s.trim().is_empty()) {
        return Err("give at least one DNS server".into());
    }
    if !del.is_empty() {
        p.push(("delete", del.join(",")));
    }
    Ok(Call::new(format!("DNS of {}", node), Method::Put, format!("{}/dns", np(node)), p).then(q_dns(node)))
}

pub fn set_timezone(node: &str, tz: &str) -> Result<Call, String> {
    let tz = tz.trim();
    if tz.is_empty() || !tz.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+')) {
        return Err("time zone like Europe/Rome".into());
    }
    Ok(Call::new(format!("Time zone of {}", node), Method::Put, format!("{}/time", np(node)), vec![("timezone", tz.to_string())]).then(q_time(node)))
}

/// Write /etc/hosts; `digest` protects against concurrent changes.
pub fn set_hosts(node: &str, data: &str, digest: &str) -> Call {
    let mut p = vec![("data", data.to_string())];
    if !digest.is_empty() {
        p.push(("digest", digest.to_string()));
    }
    Call::new(format!("/etc/hosts of {}", node), Method::Post, format!("{}/hosts", np(node)), p).then(q_hosts(node))
}

// ---------------------------------------------------------------- network

pub fn q_network(node: &str) -> Query {
    Query { key: format!("net:{}", node), path: format!("{}/network", np(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Iface {
    pub name: String,
    /// bridge / bond / eth / vlan / OVS... / alias
    pub kind: String,
    pub cidr: String,
    pub gateway: String,
    pub ports: String,
    pub active: bool,
    pub autostart: bool,
    pub comment: String,
    pub vlan_aware: bool,
}

pub fn parse_network(v: &Value) -> Vec<Iface> {
    let mut out: Vec<Iface> = arr(v)
        .iter()
        .map(|e| Iface {
            name: st(e, "iface"),
            kind: st(e, "type"),
            cidr: st(e, "cidr"),
            gateway: st(e, "gateway"),
            ports: { let p = st(e, "bridge_ports"); if p.is_empty() { st(e, "slaves") } else { p } },
            active: flag(e, "active"),
            autostart: flag(e, "autostart"),
            comment: st(e, "comments").trim().to_string(),
            vlan_aware: flag(e, "bridge_vlan_aware"),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Interfaces whose removal would cut the node off: the one with the gateway,
/// and every port / slave below it.
pub fn protected_ifaces(list: &[Iface]) -> Vec<String> {
    let mut keep: Vec<String> = list.iter().filter(|i| !i.gateway.is_empty()).map(|i| i.name.clone()).collect();
    let mut i = 0;
    while i < keep.len() {
        if let Some(f) = list.iter().find(|x| x.name == keep[i]) {
            for p in f.ports.split_whitespace() {
                if !keep.iter().any(|k| k == p) {
                    keep.push(p.to_string());
                }
            }
            // VLAN raw device (eno1.20 -> eno1)
            if let Some((raw, _)) = f.name.rsplit_once('.') {
                if !keep.iter().any(|k| k == raw) {
                    keep.push(raw.to_string());
                }
            }
        }
        i += 1;
    }
    keep
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewIface {
    /// bridge / vlan / bond
    pub kind: String,
    pub name: String,
    pub cidr: String,
    pub gateway: String,
    /// bridge ports / bond slaves (space separated) / VLAN raw device
    pub ports: String,
    pub vlan_aware: bool,
    pub bond_mode: String,
    pub comment: String,
}

pub fn valid_cidr(c: &str) -> bool {
    let Some((ip, len)) = c.split_once('/') else { return false };
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(_)) => len.parse::<u8>().map(|l| l <= 32).unwrap_or(false),
        Ok(std::net::IpAddr::V6(_)) => len.parse::<u8>().map(|l| l <= 128).unwrap_or(false),
        Err(_) => false,
    }
}

pub fn create_iface(node: &str, n: &NewIface, existing: &[Iface]) -> Result<Call, String> {
    let name = n.name.trim();
    if existing.iter().any(|i| i.name == name) {
        return Err(format!("{} already exists", name));
    }
    let ok_name = match n.kind.as_str() {
        "bridge" => name.strip_prefix("vmbr").map(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())).unwrap_or(false),
        "bond" => name.strip_prefix("bond").map(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())).unwrap_or(false),
        "vlan" => name.rsplit_once('.').map(|(raw, tag)| !raw.is_empty() && tag.parse::<u16>().map(|t| (1..4095).contains(&t)).unwrap_or(false)).unwrap_or(false),
        _ => return Err("type must be bridge, bond or vlan".into()),
    };
    if !ok_name {
        return Err(match n.kind.as_str() {
            "bridge" => "bridge names are vmbrN".into(),
            "bond" => "bond names are bondN".into(),
            _ => "VLAN names are <device>.<tag>, e.g. eno1.20 or vmbr0.20".into(),
        });
    }
    if !n.cidr.trim().is_empty() && !valid_cidr(n.cidr.trim()) {
        return Err("address as CIDR, e.g. 192.168.10.5/24".into());
    }
    if !n.gateway.trim().is_empty() {
        if n.cidr.trim().is_empty() {
            return Err("a gateway needs an address".into());
        }
        if existing.iter().any(|i| !i.gateway.is_empty()) {
            return Err("the node already has a default gateway".into());
        }
    }
    let mut p: Vec<(&str, String)> = vec![("iface", name.to_string()), ("type", n.kind.clone()), ("autostart", "1".into())];
    let ports = n.ports.split([' ', ',']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    match n.kind.as_str() {
        "bridge" => {
            if !ports.is_empty() {
                p.push(("bridge_ports", ports));
            }
            if n.vlan_aware {
                p.push(("bridge_vlan_aware", "1".into()));
            }
        }
        "bond" => {
            if ports.is_empty() {
                return Err("a bond needs at least one slave".into());
            }
            p.push(("slaves", ports));
            p.push(("bond_mode", if n.bond_mode.is_empty() { "active-backup".into() } else { n.bond_mode.clone() }));
        }
        _ => {}
    }
    if !n.cidr.trim().is_empty() {
        p.push(("cidr", n.cidr.trim().to_string()));
    }
    if !n.gateway.trim().is_empty() {
        p.push(("gateway", n.gateway.trim().to_string()));
    }
    if !n.comment.trim().is_empty() {
        p.push(("comments", n.comment.trim().to_string()));
    }
    Ok(Call::new(format!("New interface {} on {} (pending)", name, node), Method::Post, format!("{}/network", np(node)), p).then(q_network(node)))
}

pub fn delete_iface(node: &str, name: &str, list: &[Iface]) -> Result<Call, String> {
    if protected_ifaces(list).iter().any(|p| p == name) {
        return Err(format!("{} carries the management connection of the node", name));
    }
    Ok(Call::new(format!("Delete interface {} on {} (pending)", name, node), Method::Delete, format!("{}/network/{}", np(node), enc(name)), vec![]).then(q_network(node)))
}

/// Apply the pending changes (ifreload).
pub fn network_apply(node: &str) -> Call {
    Call::new(format!("Apply network configuration of {}", node), Method::Put, format!("{}/network", np(node)), vec![]).then(q_network(node))
}

/// Drop the pending changes.
pub fn network_revert(node: &str) -> Call {
    Call::new(format!("Revert pending network changes of {}", node), Method::Delete, format!("{}/network", np(node)), vec![]).then(q_network(node))
}

// ---------------------------------------------------------------- bulk

/// startall / stopall / migrateall (`target` for migrateall).
pub fn bulk(node: &str, action: &str, target: &str) -> Result<Call, String> {
    let p: Vec<(&str, String)> = match action {
        "startall" | "stopall" => vec![],
        "migrateall" => {
            if target.is_empty() || target == node {
                return Err("choose another node as target".into());
            }
            vec![("target", target.to_string()), ("with-local-disks", "1".into())]
        }
        _ => return Err("unknown bulk action".into()),
    };
    Ok(Call::new(format!("{} on {}", action, node), Method::Post, format!("{}/{}", np(node), action), p).timeout(6 * 3600))
}

// ---------------------------------------------------------------- ACME

pub fn q_node_config(node: &str) -> Query {
    Query { key: format!("nodecfg:{}", node), path: format!("{}/config", np(node)) }
}
pub fn q_acme_accounts() -> Query {
    Query { key: "acme:accounts".into(), path: "/cluster/acme/account".into() }
}
pub fn q_acme_plugins() -> Query {
    Query { key: "acme:plugins".into(), path: "/cluster/acme/plugins".into() }
}

/// ACME domains configured on the node (`acmedomainN` = "domain=x,plugin=y" or "x").
pub fn acme_domains(cfg: &Value) -> Vec<String> {
    let mut d: Vec<String> = Vec::new();
    if let Some(o) = cfg.as_object() {
        for (k, v) in o {
            if k.starts_with("acmedomain") {
                let s = v.as_str().unwrap_or("");
                let dom = s.split(',').find_map(|p| p.strip_prefix("domain=")).unwrap_or_else(|| s.split(',').next().unwrap_or(""));
                if !dom.is_empty() {
                    d.push(dom.to_string());
                }
            }
        }
        if let Some(a) = o.get("acme").and_then(|v| v.as_str()) {
            for p in a.split(',') {
                if let Some(ds) = p.strip_prefix("domains=") {
                    d.extend(ds.split(';').filter(|x| !x.is_empty()).map(String::from));
                }
            }
        }
    }
    d.sort();
    d.dedup();
    d
}

/// Order (`renew` = false) or renew the node certificate.
pub fn acme_certificate(node: &str, renew: bool) -> Call {
    Call::new(
        format!("{} ACME certificate of {}", if renew { "Renew" } else { "Order" }, node),
        if renew { Method::Put } else { Method::Post },
        format!("{}/certificates/acme/certificate", np(node)),
        if renew { vec![("force", "1".to_string())] } else { vec![] },
    )
    .timeout(900)
    .then(super::admin::q_certs(node))
}

// ---------------------------------------------------------------- tasks

pub fn q_tasks() -> Query {
    Query { key: "tasks".into(), path: "/cluster/tasks".into() }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskRow {
    pub upid: String,
    pub node: String,
    pub kind: String,
    pub id: String,
    pub user: String,
    pub start: u64,
    pub end: u64,
    pub status: String,
}

pub fn parse_tasks(v: &Value) -> Vec<TaskRow> {
    let mut out: Vec<TaskRow> = arr(v)
        .iter()
        .map(|e| TaskRow { upid: st(e, "upid"), node: st(e, "node"), kind: st(e, "type"), id: st(e, "id"), user: st(e, "user"), start: num(e, "starttime"), end: num(e, "endtime"), status: st(e, "status") })
        .filter(|t| !t.upid.is_empty())
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.start));
    out
}

pub fn q_task_log(upid: &str) -> Option<Query> {
    let node = super::admin::upid_node(upid)?;
    Some(Query { key: format!("tasklog:{}", upid), path: format!("{}/tasks/{}/log?limit=5000", np(node), enc(upid)) })
}

// ---------------------------------------------------------------- storage content

pub fn q_content(node: &str, storage: &str) -> Query {
    Query { key: format!("content:{}:{}", node, storage), path: format!("{}/storage/{}/content", np(node), enc(storage)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Content {
    pub volid: String,
    /// iso / vztmpl / backup / images / rootdir / snippets / import
    pub content: String,
    pub size: u64,
    pub ctime: u64,
    pub vmid: u64,
    pub notes: String,
    pub protected: bool,
    pub format: String,
}

pub fn parse_content(v: &Value) -> Vec<Content> {
    let mut out: Vec<Content> = arr(v)
        .iter()
        .map(|e| Content {
            volid: st(e, "volid"),
            content: st(e, "content"),
            size: num(e, "size"),
            ctime: num(e, "ctime"),
            vmid: num(e, "vmid"),
            notes: st(e, "notes"),
            protected: flag(e, "protected"),
            format: st(e, "format"),
        })
        .filter(|c| !c.volid.is_empty())
        .collect();
    out.sort_by(|a, b| a.content.cmp(&b.content).then_with(|| a.volid.cmp(&b.volid)));
    out
}

pub fn delete_volume(node: &str, storage: &str, c: &Content) -> Result<Call, String> {
    if c.protected {
        return Err("the backup is protected: remove the protection first".into());
    }
    if matches!(c.content.as_str(), "images" | "rootdir") && c.vmid > 0 {
        return Err("disk images of a guest are removed from the guest (Storage tab)".into());
    }
    Ok(Call::new(format!("Delete {}", c.volid), Method::Delete, format!("{}/storage/{}/content/{}", np(node), enc(storage), enc(&c.volid)), vec![]).then(q_content(node, storage)))
}

/// Notes and protection of a backup.
pub fn set_volume_attrs(node: &str, storage: &str, volid: &str, notes: &str, protected: bool) -> Call {
    Call::new(
        format!("Attributes of {}", volid),
        Method::Put,
        format!("{}/storage/{}/content/{}", np(node), enc(storage), enc(volid)),
        vec![("notes", notes.to_string()), ("protected", if protected { "1" } else { "0" }.into())],
    )
    .then(q_content(node, storage))
}

/// Dry run of the retention on a storage (optionally one guest).
pub fn q_prune(node: &str, storage: &str, vmid: Option<u64>) -> Query {
    let mut path = format!("{}/storage/{}/prunebackups", np(node), enc(storage));
    if let Some(v) = vmid {
        path.push_str(&format!("?vmid={}", v));
    }
    Query { key: format!("prune:{}:{}", node, storage), path }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PruneMark {
    pub volid: String,
    pub vmid: u64,
    pub ctime: u64,
    /// keep / remove / protected / renamed
    pub mark: String,
}

pub fn parse_prune(v: &Value) -> Vec<PruneMark> {
    let mut out: Vec<PruneMark> = arr(v).iter().map(|e| PruneMark { volid: st(e, "volid"), vmid: num(e, "vmid"), ctime: num(e, "ctime"), mark: st(e, "mark") }).collect();
    out.sort_by(|a, b| a.vmid.cmp(&b.vmid).then(b.ctime.cmp(&a.ctime)));
    out
}

pub fn prune(node: &str, storage: &str, vmid: Option<u64>) -> Call {
    let mut path = format!("{}/storage/{}/prunebackups", np(node), enc(storage));
    if let Some(v) = vmid {
        path.push_str(&format!("?vmid={}", v));
    }
    Call::new(format!("Prune backups on {}", storage), Method::Delete, path, vec![]).timeout(3600).then(q_content(node, storage)).then(q_prune(node, storage, vmid))
}

// ---------------------------------------------------------------- appliance templates

pub fn q_aplinfo(node: &str) -> Query {
    Query { key: format!("apl:{}", node), path: format!("{}/aplinfo", np(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Appliance {
    pub template: String,
    pub section: String,
    pub headline: String,
    pub version: String,
}

pub fn parse_aplinfo(v: &Value) -> Vec<Appliance> {
    let mut out: Vec<Appliance> = arr(v)
        .iter()
        .map(|e| Appliance { template: st(e, "template"), section: st(e, "section"), headline: st(e, "headline"), version: st(e, "version") })
        .filter(|a| !a.template.is_empty())
        .collect();
    out.sort_by(|a, b| a.section.cmp(&b.section).then_with(|| a.template.cmp(&b.template)));
    out
}

pub fn download_appliance(node: &str, storage: &str, template: &str) -> Call {
    Call::new(format!("Download {} to {}", template, storage), Method::Post, format!("{}/aplinfo", np(node)), vec![("storage", storage.to_string()), ("template", template.to_string())])
        .timeout(3600)
        .then(q_content(node, storage))
}

// ---------------------------------------------------------------- storage definitions

pub fn q_storages() -> Query {
    Query { key: "storages".into(), path: "/storage".into() }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StorageDef {
    pub id: String,
    pub kind: String,
    pub content: String,
    pub shared: bool,
    pub disabled: bool,
    pub nodes: String,
    /// path / server:export / pool, for display
    pub target: String,
}

pub fn parse_storages(v: &Value) -> Vec<StorageDef> {
    let mut out: Vec<StorageDef> = arr(v)
        .iter()
        .map(|e| {
            let target = [st(e, "path"), [st(e, "server"), st(e, "export"), st(e, "share"), st(e, "datastore")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(":"), st(e, "pool"), st(e, "vgname"), st(e, "thinpool")]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            StorageDef { id: st(e, "storage"), kind: st(e, "type"), content: st(e, "content"), shared: flag(e, "shared"), disabled: flag(e, "disable"), nodes: st(e, "nodes"), target }
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewStorage {
    /// dir / nfs / cifs / pbs
    pub kind: String,
    pub id: String,
    pub path: String,
    pub server: String,
    /// NFS export / CIFS share / PBS datastore
    pub export: String,
    pub username: String,
    pub password: String,
    pub domain: String,
    pub fingerprint: String,
    pub content: Vec<String>,
}

pub fn create_storage(s: &NewStorage) -> Result<Call, String> {
    let id = s.id.trim();
    if !valid_pool_name(id) {
        return Err("storage id: a letter, then letters, digits, - or _".into());
    }
    let mut p: Vec<(&str, String)> = vec![("storage", id.to_string()), ("type", s.kind.clone())];
    let need = |v: &str, what: &str| if v.trim().is_empty() { Err(format!("{} is required", what)) } else { Ok(v.trim().to_string()) };
    match s.kind.as_str() {
        "dir" => p.push(("path", need(&s.path, "the path")?)),
        "nfs" => {
            p.push(("server", need(&s.server, "the server")?));
            p.push(("export", need(&s.export, "the export")?));
        }
        "cifs" => {
            p.push(("server", need(&s.server, "the server")?));
            p.push(("share", need(&s.export, "the share")?));
            if !s.username.trim().is_empty() {
                p.push(("username", s.username.trim().to_string()));
                p.push(("password", s.password.clone()));
            }
            if !s.domain.trim().is_empty() {
                p.push(("domain", s.domain.trim().to_string()));
            }
        }
        "pbs" => {
            p.push(("server", need(&s.server, "the server")?));
            p.push(("datastore", need(&s.export, "the datastore")?));
            p.push(("username", need(&s.username, "the user (user@pbs or a token id)")?));
            p.push(("password", need(&s.password, "the password / token secret")?));
            if !s.fingerprint.trim().is_empty() {
                p.push(("fingerprint", s.fingerprint.trim().to_string()));
            }
        }
        _ => return Err("type must be dir, nfs, cifs or pbs".into()),
    }
    let content = if s.kind == "pbs" { vec!["backup".to_string()] } else { s.content.clone() };
    if content.is_empty() {
        return Err("choose at least one content type".into());
    }
    p.push(("content", content.join(",")));
    Ok(Call::new(format!("New storage {}", id), Method::Post, "/storage", p).timeout(300).then(q_storages()))
}

pub fn storage_enable(id: &str, enable: bool) -> Call {
    let p = if enable { vec![("delete", "disable".to_string())] } else { vec![("disable", "1".to_string())] };
    Call::new(format!("Storage {} {}", id, if enable { "enabled" } else { "disabled" }), Method::Put, format!("/storage/{}", enc(id)), p).then(q_storages())
}

/// Remove the definition only (data stays on the target).
pub fn storage_remove(id: &str) -> Call {
    Call::new(format!("Remove storage {} (data kept)", id), Method::Delete, format!("/storage/{}", enc(id)), vec![]).then(q_storages())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn disk(dev: &str, used: &str) -> Disk {
        Disk { dev: dev.into(), used: used.into(), ..Default::default() }
    }

    #[test]
    fn disks() {
        let d = parse_disks(&json!([{"devpath": "/dev/sdb", "model": "X", "size": 100, "type": "ssd", "health": "PASSED", "wearout": 97, "used": "LVM"}, {"devpath": "/dev/nvme0n1", "wearout": "N/A"}]));
        assert_eq!((d[0].dev.as_str(), d[0].wearout), ("/dev/nvme0n1", None));
        assert_eq!(d[1].wearout, Some(97));
        assert!(wipe_disk("pve1", &disk("/dev/sdb", "LVM")).is_err());
        assert!(wipe_disk("pve1", &disk("/dev/sdb; rm", "")).is_err());
        assert_eq!(wipe_disk("pve1", &disk("/dev/sdb", "")).unwrap().param("disk"), Some("/dev/sdb"));
        assert!(init_gpt("pve1", &disk("/dev/sdc", "partitions")).is_err());
        let (h, l) = parse_smart(&json!({"health": "PASSED", "attributes": [{"id": 5, "name": "Reallocated_Sector_Ct", "raw": "0", "value": 100, "worst": 100, "threshold": 10}]}));
        assert_eq!(h, "PASSED");
        assert!(l[0].contains("Reallocated_Sector_Ct"));
        assert_eq!(q_smart("pve1", "/dev/sda").path, "/nodes/pve1/disks/smart?disk=%2Fdev%2Fsda");
        let devs = vec!["/dev/sdb".to_string(), "/dev/sdc".to_string()];
        assert!(create_zfs("pve1", "tank", "raidz", &devs, "", true).is_err());
        let c = create_zfs("pve1", "tank", "mirror", &devs, "", true).unwrap();
        assert_eq!((c.param("devices"), c.param("compression")), (Some("/dev/sdb,/dev/sdc"), Some("on")));
        assert!(create_zfs("pve1", "1tank", "single", &devs, "", true).is_err());
        assert!(create_lvmthin("pve1", "data2", "/dev/sdd", true).is_ok());
        assert_eq!(parse_lvm(&json!({"children": [{"name": "pve", "size": 100, "free": 30}]}))[0].used, 70);
        assert_eq!(parse_lvmthin(&json!([{"lv": "data", "vg": "pve", "lv_size": 50, "used": 5}]))[0].name, "pve/data");
        assert_eq!(parse_zfs(&json!([{"name": "rpool", "size": 10, "alloc": 2, "health": "ONLINE"}]))[0].health, "ONLINE");
    }

    #[test]
    fn system() {
        let d = parse_dns(&json!({"search": "lan", "dns1": "1.1.1.1"}));
        assert_eq!(d.servers[0], "1.1.1.1");
        let c = set_dns("pve1", &d).unwrap();
        assert_eq!(c.param("delete"), Some("dns2,dns3"));
        assert!(set_dns("pve1", &Dns { servers: ["x".into(), String::new(), String::new()], ..d.clone() }).is_err());
        assert!(set_dns("pve1", &Dns { search: String::new(), ..d }).is_err());
        assert!(set_timezone("pve1", "Europe/Rome").is_ok() && set_timezone("pve1", "a b").is_err());
        assert_eq!(set_hosts("pve1", "127.0.0.1 localhost\n", "abc").param("digest"), Some("abc"));
    }

    #[test]
    fn network() {
        let list = parse_network(&json!([
            {"iface": "vmbr0", "type": "bridge", "cidr": "10.0.0.2/24", "gateway": "10.0.0.1", "bridge_ports": "bond0", "active": 1},
            {"iface": "bond0", "type": "bond", "slaves": "eno1 eno2"},
            {"iface": "eno1", "type": "eth"}, {"iface": "eno2", "type": "eth"}, {"iface": "eno3", "type": "eth"},
            {"iface": "vmbr1", "type": "bridge"}
        ]));
        let prot = protected_ifaces(&list);
        assert!(["vmbr0", "bond0", "eno1", "eno2"].iter().all(|x| prot.contains(&x.to_string())));
        assert!(!prot.contains(&"eno3".to_string()));
        assert!(delete_iface("pve1", "eno1", &list).is_err());
        assert_eq!(delete_iface("pve1", "vmbr1", &list).unwrap().path, "/nodes/pve1/network/vmbr1");
        let b = NewIface { kind: "bridge".into(), name: "vmbr2".into(), ports: "eno3".into(), vlan_aware: true, ..Default::default() };
        let c = create_iface("pve1", &b, &list).unwrap();
        assert_eq!((c.param("bridge_ports"), c.param("bridge_vlan_aware")), (Some("eno3"), Some("1")));
        assert!(create_iface("pve1", &NewIface { name: "vmbr1".into(), ..b.clone() }, &list).is_err());
        assert!(create_iface("pve1", &NewIface { name: "br9".into(), ..b.clone() }, &list).is_err());
        assert!(create_iface("pve1", &NewIface { cidr: "10.1.0.1/24".into(), gateway: "10.1.0.254".into(), ..b.clone() }, &list).is_err());
        let v = NewIface { kind: "vlan".into(), name: "eno3.20".into(), cidr: "10.20.0.5/24".into(), ..Default::default() };
        assert!(create_iface("pve1", &v, &list).is_ok());
        assert!(create_iface("pve1", &NewIface { name: "eno3.5000".into(), ..v }, &list).is_err());
        assert!(create_iface("pve1", &NewIface { kind: "bond".into(), name: "bond1".into(), ..Default::default() }, &list).is_err());
        assert!(valid_cidr("fd00::1/64") && !valid_cidr("10.0.0.1/33") && !valid_cidr("10.0.0.1"));
        assert_eq!(network_apply("pve1").method, Method::Put);
        assert_eq!(network_revert("pve1").method, Method::Delete);
    }

    #[test]
    fn bulk_acme_tasks() {
        assert!(bulk("pve1", "migrateall", "pve1").is_err());
        assert_eq!(bulk("pve1", "migrateall", "pve2").unwrap().param("target"), Some("pve2"));
        assert!(bulk("pve1", "rm", "").is_err());
        assert_eq!(acme_domains(&json!({"acmedomain0": "domain=pve1.example.com,plugin=cf", "acmedomain1": "b.example.com", "acme": "account=default,domains=c.example.com;pve1.example.com"})), vec!["b.example.com", "c.example.com", "pve1.example.com"]);
        assert_eq!(acme_certificate("pve1", true).method, Method::Put);
        let t = parse_tasks(&json!([{"upid": "UPID:pve1:1:1:5:vzdump:100:root@pam:", "starttime": 5}, {"upid": "UPID:pve2:1:1:9:qmstart:101:root@pam:", "starttime": 9}]));
        assert_eq!(t[0].start, 9);
        assert!(q_task_log(&t[0].upid).unwrap().path.starts_with("/nodes/pve2/tasks/UPID%3Apve2"));
        assert!(q_task_log("x").is_none());
    }

    #[test]
    fn storage() {
        let c = parse_content(&json!([{"volid": "nfs:backup/vzdump-qemu-100.vma.zst", "content": "backup", "vmid": 100, "protected": 1}, {"volid": "nfs:iso/a.iso", "content": "iso"}, {"volid": "nfs:100/vm-100-disk-0.qcow2", "content": "images", "vmid": 100}]));
        assert_eq!(c[0].content, "backup");
        assert!(delete_volume("pve1", "nfs", &c[0]).is_err());
        assert!(delete_volume("pve1", "nfs", &c[1]).is_err());
        assert_eq!(delete_volume("pve1", "nfs", &c[2]).unwrap().path, "/nodes/pve1/storage/nfs/content/nfs%3Aiso%2Fa.iso");
        assert_eq!(set_volume_attrs("pve1", "nfs", "v", "n", true).param("protected"), Some("1"));
        assert_eq!(q_prune("pve1", "nfs", Some(100)).path, "/nodes/pve1/storage/nfs/prunebackups?vmid=100");
        assert_eq!(prune("pve1", "nfs", None).method, Method::Delete);
        assert_eq!(parse_prune(&json!([{"volid": "a", "vmid": 1, "ctime": 1, "mark": "keep"}, {"volid": "b", "vmid": 1, "ctime": 2, "mark": "remove"}]))[0].volid, "b");
        assert_eq!(parse_aplinfo(&json!([{"template": "debian-12.tar.zst", "section": "system"}, {"template": "", "section": "x"}])).len(), 1);
        assert_eq!(download_appliance("pve1", "local", "t").param("template"), Some("t"));
        let s = parse_storages(&json!([{"storage": "nfs", "type": "nfs", "server": "10.0.0.9", "export": "/srv", "content": "backup,iso", "shared": 1}]));
        assert_eq!(s[0].target, "10.0.0.9:/srv");
        let n = NewStorage { kind: "nfs".into(), id: "nas".into(), server: "10.0.0.9".into(), export: "/srv".into(), content: vec!["iso".into(), "backup".into()], ..Default::default() };
        assert_eq!(create_storage(&n).unwrap().param("content"), Some("iso,backup"));
        assert!(create_storage(&NewStorage { export: String::new(), ..n.clone() }).is_err());
        assert!(create_storage(&NewStorage { content: vec![], ..n.clone() }).is_err());
        let pbs = NewStorage { kind: "pbs".into(), id: "pbs1".into(), server: "pbs".into(), export: "ds".into(), username: "u@pbs".into(), password: "p".into(), ..Default::default() };
        assert_eq!(create_storage(&pbs).unwrap().param("content"), Some("backup"));
        assert_eq!(storage_enable("nas", true).param("delete"), Some("disable"));
        assert_eq!(storage_remove("nas").method, Method::Delete);
    }
}
