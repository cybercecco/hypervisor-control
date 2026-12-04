//! Proxmox VE administration calls beyond the XCP-ng model: clone, templates,
//! guest options, disk moves, firewall, node updates and services, replication,
//! resource pools, Ceph status, certificates, syslog, downloads to a storage.
//!
//! The UI builds a [`Query`] (read, answered by `XenEvent::PveData`) or a
//! [`Call`] (write, answered by `XenEvent::TaskCompleted`) with the builders
//! below, so every path and parameter set is in one place and unit tested.
//! Answers are parsed here as well.

use super::api::enc;
use serde_json::Value;

/// Read request: `GET path`, answered as `PveData { key, .. }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub key: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Method {
    Post,
    Put,
    Delete,
}

/// Write request. A UPID answer is waited for (the node is taken from the UPID).
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// Shown in the task list / events ("Clone of 100", ...)
    pub label: String,
    pub method: Method,
    /// Path below `/api2/json`; DELETE parameters go in the query string
    pub path: String,
    pub params: Vec<(String, String)>,
    pub timeout_secs: u64,
    /// Re-read after the call (also after a failure), so the window shows the new state
    pub requery: Vec<Query>,
    /// Send the answer of the call itself as `PveData { key: reply }` (token secrets, exec pids)
    pub reply: Option<String>,
}

const MIN: u64 = 60;

impl Call {
    pub(crate) fn new(label: impl Into<String>, method: Method, path: impl Into<String>, params: Vec<(&str, String)>) -> Self {
        Call {
            label: label.into(),
            method,
            path: path.into(),
            params: params.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            timeout_secs: 15 * MIN,
            requery: Vec::new(),
            reply: None,
        }
    }
    pub(crate) fn replying(mut self, key: impl Into<String>) -> Self {
        self.reply = Some(key.into());
        self
    }
    pub fn then(mut self, q: Query) -> Self {
        self.requery.push(q);
        self
    }
    pub(crate) fn timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }
    #[cfg(test)]
    pub fn param(&self, k: &str) -> Option<&str> {
        self.params.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str())
    }
}

/// Node of a task id (`UPID:node:pid:pstart:start:type:id:user:`).
pub fn upid_node(upid: &str) -> Option<&str> {
    let mut p = upid.split(':');
    (p.next()? == "UPID").then_some(())?;
    p.next().filter(|n| !n.is_empty())
}

/// `/nodes/<n>/<qemu|lxc>/<vmid>`
pub fn guest_path(node: &str, kind: &str, vmid: u64) -> String {
    format!("/nodes/{}/{}/{}", enc(node), if kind == "lxc" { "lxc" } else { "qemu" }, vmid)
}

pub(crate) fn what(kind: &str, vmid: u64) -> String {
    format!("{} {}", if kind == "lxc" { "CT" } else { "VM" }, vmid)
}

// ---------------------------------------------------------------- guests

/// Delete a stopped guest, with its disks, replication jobs, backup-job and HA entries.
pub fn delete_guest(node: &str, kind: &str, vmid: u64) -> Call {
    Call::new(
        format!("Delete {}", what(kind, vmid)),
        Method::Delete,
        format!("{}?purge=1&destroy-unreferenced-disks=1", guest_path(node, kind, vmid)),
        vec![],
    )
}

pub fn convert_to_template(node: &str, kind: &str, vmid: u64) -> Call {
    Call::new(format!("Convert {} to template", what(kind, vmid)), Method::Post, format!("{}/template", guest_path(node, kind, vmid)), vec![])
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CloneSpec {
    pub node: String,
    pub kind: String,
    pub vmid: u64,
    pub newid: u64,
    pub name: String,
    /// "" = same node
    pub target: String,
    /// false = linked clone (only from a template)
    pub full: bool,
    /// "" = same storage as the source (full clones only)
    pub storage: String,
    /// "" = current state
    pub snapname: String,
    pub description: String,
}

pub fn clone(s: &CloneSpec) -> Result<Call, String> {
    if s.newid < 100 {
        return Err("the new VMID must be 100 or higher".into());
    }
    if s.newid == s.vmid {
        return Err("the new VMID must differ from the source".into());
    }
    let mut p: Vec<(&str, String)> = vec![("newid", s.newid.to_string())];
    let name = s.name.trim();
    if !name.is_empty() {
        if !valid_dns_name(name) {
            return Err(format!("'{}' is not a valid name (letters, digits, '-' and '.')", name));
        }
        p.push((if s.kind == "lxc" { "hostname" } else { "name" }, name.to_string()));
    }
    if !s.target.is_empty() && s.target != s.node {
        p.push(("target", s.target.clone()));
    }
    p.push(("full", if s.full { "1" } else { "0" }.into()));
    if s.full && !s.storage.is_empty() {
        p.push(("storage", s.storage.clone()));
    }
    if !s.snapname.is_empty() {
        p.push(("snapname", s.snapname.clone()));
    }
    if !s.description.trim().is_empty() {
        p.push(("description", s.description.trim().to_string()));
    }
    Ok(Call::new(format!("Clone of {} as {}", what(&s.kind, s.vmid), s.newid), Method::Post, format!("{}/clone", guest_path(&s.node, &s.kind, s.vmid)), p).timeout(6 * 3600))
}

/// Host names as Proxmox accepts them for `name` / `hostname`.
pub fn valid_dns_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63 * 4
        && s.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

pub fn snapshot_description(node: &str, kind: &str, vmid: u64, snap: &str, description: &str) -> Call {
    Call::new(
        format!("Snapshot {} of {}", snap, what(kind, vmid)),
        Method::Put,
        format!("{}/snapshot/{}/config", guest_path(node, kind, vmid), enc(snap)),
        vec![("description", description.to_string())],
    )
}

/// Options of the guest tools window, read from / written to the configuration.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GuestOptions {
    pub onboot: bool,
    pub protection: bool,
    /// Tags, lower case, without separators
    pub tags: Vec<String>,
    /// Start order (None = any)
    pub order: Option<u32>,
    /// Seconds to wait after starting this guest
    pub up: Option<u32>,
    /// Shutdown timeout
    pub down: Option<u32>,
}

impl GuestOptions {
    pub fn from_config(cfg: &Value) -> Self {
        let flag = |k: &str| match cfg.get(k) {
            Some(Value::Number(n)) => n.as_u64() == Some(1),
            Some(Value::String(s)) => s == "1",
            Some(Value::Bool(b)) => *b,
            _ => false,
        };
        let s = |k: &str| cfg.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut o = GuestOptions { onboot: flag("onboot"), protection: flag("protection"), tags: parse_tags(&s("tags")), ..Default::default() };
        for kv in s("startup").split(',') {
            let (k, v) = kv.split_once('=').unwrap_or(("order", kv));
            let n = v.trim().parse().ok();
            match k.trim() {
                "order" => o.order = n,
                "up" => o.up = n,
                "down" => o.down = n,
                _ => {}
            }
        }
        o
    }

    /// `order=1,up=30,down=60`; "" when nothing is set
    pub fn startup(&self) -> String {
        [("order", self.order), ("up", self.up), ("down", self.down)]
            .iter()
            .filter_map(|(k, v)| v.map(|n| format!("{}={}", k, n)))
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// `1` / `"1"` / `true`
pub(crate) fn flag(v: &Value, k: &str) -> bool {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        Some(Value::String(s)) => s == "1",
        Some(Value::Bool(b)) => *b,
        _ => false,
    }
}

/// Proxmox stores tags separated by `;` (older versions: spaces or commas).
pub fn parse_tags(s: &str) -> Vec<String> {
    let mut t: Vec<String> = s.split([';', ',', ' ']).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
    t.dedup();
    t
}

pub fn valid_tag(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '.'))
}

pub fn set_options(node: &str, kind: &str, vmid: u64, o: &GuestOptions) -> Result<Call, String> {
    if let Some(bad) = o.tags.iter().find(|t| !valid_tag(t)) {
        return Err(format!("invalid tag '{}' (letters, digits, - _ + .)", bad));
    }
    let mut p: Vec<(&str, String)> = vec![("onboot", if o.onboot { "1" } else { "0" }.into()), ("protection", if o.protection { "1" } else { "0" }.into())];
    let mut del = Vec::new();
    if o.tags.is_empty() {
        del.push("tags");
    } else {
        p.push(("tags", o.tags.join(";")));
    }
    let st = o.startup();
    if st.is_empty() {
        del.push("startup");
    } else {
        p.push(("startup", st));
    }
    if !del.is_empty() {
        p.push(("delete", del.join(",")));
    }
    Ok(Call::new(format!("Options of {}", what(kind, vmid)), Method::Put, format!("{}/config", guest_path(node, kind, vmid)), p))
}

/// Replace the tags of a guest (`tags` = `a;b`, or `delete=tags` when none is left).
pub fn set_tags(node: &str, kind: &str, vmid: u64, tags: &[String]) -> Result<Call, String> {
    if let Some(bad) = tags.iter().find(|t| !valid_tag(t)) {
        return Err(format!("invalid tag '{}' (letters, digits, - _ + .)", bad));
    }
    let p = if tags.is_empty() { ("delete", "tags".to_string()) } else { ("tags", tags.join(";")) };
    Ok(Call::new(format!("Tags of {}", what(kind, vmid)), Method::Put, format!("{}/config", guest_path(node, kind, vmid)), vec![p]))
}

/// Disks of a configuration that can be moved (not CD-ROMs, not unused / passthrough).
pub fn movable_disks(kind: &str, cfg: &Value) -> Vec<(String, String)> {
    let Some(obj) = cfg.as_object() else { return Vec::new() };
    let prefixes: &[&str] = if kind == "lxc" { &["rootfs", "mp"] } else { &["scsi", "virtio", "sata", "ide", "efidisk", "tpmstate"] };
    let mut out: Vec<(String, String)> = obj
        .iter()
        .filter(|(k, _)| {
            prefixes.iter().any(|p| k.strip_prefix(p).map(|r| r.is_empty() || r.chars().all(|c| c.is_ascii_digit())).unwrap_or(false))
        })
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .filter(|(_, v)| !v.contains("media=cdrom") && !v.starts_with('/') && v.contains(':'))
        .collect();
    out.sort();
    out
}

pub fn move_disk(node: &str, kind: &str, vmid: u64, disk: &str, storage: &str, delete_source: bool) -> Call {
    let (ep, key) = if kind == "lxc" { ("move_volume", "volume") } else { ("move_disk", "disk") };
    Call::new(
        format!("Move {} of {} to {}", disk, what(kind, vmid), storage),
        Method::Post,
        format!("{}/{}", guest_path(node, kind, vmid), ep),
        vec![(key, disk.to_string()), ("storage", storage.to_string()), ("delete", if delete_source { "1" } else { "0" }.into())],
    )
    .timeout(6 * 3600)
}

// ---------------------------------------------------------------- firewall

/// `/cluster/firewall` or `<guest path>/firewall`
pub fn guest_fw_base(node: &str, kind: &str, vmid: u64) -> String {
    format!("{}/firewall", guest_path(node, kind, vmid))
}

pub fn q_fw_options(key: &str, base: &str) -> Query {
    Query { key: format!("{}:fwopt", key), path: format!("{}/options", base) }
}

pub fn q_fw_rules(key: &str, base: &str) -> Query {
    Query { key: format!("{}:fwrules", key), path: format!("{}/rules", base) }
}

pub fn fw_enable(base: &str, enable: bool) -> Call {
    Call::new(
        format!("Firewall {}", if enable { "on" } else { "off" }),
        Method::Put,
        format!("{}/options", base),
        vec![("enable", if enable { "1" } else { "0" }.into())],
    )
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FwRule {
    pub pos: u32,
    /// in / out / group
    pub dir: String,
    /// ACCEPT / DROP / REJECT (or the group name)
    pub action: String,
    pub enable: bool,
    pub macro_: String,
    pub proto: String,
    pub source: String,
    pub dest: String,
    pub dport: String,
    pub sport: String,
    pub iface: String,
    pub comment: String,
}

pub fn parse_fw_rules(v: &Value) -> Vec<FwRule> {
    let s = |e: &Value, k: &str| match e.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let mut out: Vec<FwRule> = arr(v)
        .iter()
        .map(|e| FwRule {
            pos: e.get("pos").and_then(|p| p.as_u64()).unwrap_or(0) as u32,
            dir: s(e, "type"),
            action: s(e, "action"),
            enable: s(e, "enable") == "1",
            macro_: s(e, "macro"),
            proto: s(e, "proto"),
            source: s(e, "source"),
            dest: s(e, "dest"),
            dport: s(e, "dport"),
            sport: s(e, "sport"),
            iface: s(e, "iface"),
            comment: s(e, "comment"),
        })
        .collect();
    out.sort_by_key(|r| r.pos);
    out
}

pub fn fw_rule_add(base: &str, r: &FwRule) -> Result<Call, String> {
    if !matches!(r.dir.as_str(), "in" | "out") {
        return Err("direction must be in or out".into());
    }
    if !matches!(r.action.as_str(), "ACCEPT" | "DROP" | "REJECT") {
        return Err("action must be ACCEPT, DROP or REJECT".into());
    }
    if !r.dport.is_empty() && r.proto.is_empty() && r.macro_.is_empty() {
        return Err("a destination port needs a protocol (tcp / udp)".into());
    }
    let mut p: Vec<(&str, String)> = vec![("type", r.dir.clone()), ("action", r.action.clone()), ("enable", if r.enable { "1" } else { "0" }.into())];
    for (k, v) in [("macro", &r.macro_), ("proto", &r.proto), ("source", &r.source), ("dest", &r.dest), ("dport", &r.dport), ("sport", &r.sport), ("iface", &r.iface), ("comment", &r.comment)] {
        if !v.trim().is_empty() {
            p.push((k, v.trim().to_string()));
        }
    }
    Ok(Call::new("Firewall rule", Method::Post, format!("{}/rules", base), p))
}

pub fn fw_rule_delete(base: &str, pos: u32) -> Call {
    Call::new(format!("Delete firewall rule {}", pos), Method::Delete, format!("{}/rules/{}", base, pos), vec![])
}

pub fn fw_rule_toggle(base: &str, pos: u32, enable: bool) -> Call {
    Call::new(
        format!("Firewall rule {} {}", pos, if enable { "on" } else { "off" }),
        Method::Put,
        format!("{}/rules/{}", base, pos),
        vec![("enable", if enable { "1" } else { "0" }.into())],
    )
}

// ---------------------------------------------------------------- nodes

pub fn q_guest_config(node: &str, kind: &str, vmid: u64) -> Query {
    Query { key: format!("cfg:{}:{}", kind, vmid), path: format!("{}/config", guest_path(node, kind, vmid)) }
}

pub fn q_updates(node: &str) -> Query {
    Query { key: format!("apt:{}", node), path: format!("/nodes/{}/apt/update", enc(node)) }
}

pub fn apt_refresh(node: &str) -> Call {
    Call::new(format!("Refresh package index on {}", node), Method::Post, format!("/nodes/{}/apt/update", enc(node)), vec![]).then(q_updates(node))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AptUpdate {
    pub package: String,
    pub old: String,
    pub new: String,
    pub title: String,
    pub origin: String,
}

pub fn parse_updates(v: &Value) -> Vec<AptUpdate> {
    let mut out: Vec<AptUpdate> = arr(v)
        .iter()
        .map(|e| AptUpdate { package: st(e, "Package"), old: st(e, "OldVersion"), new: st(e, "Version"), title: st(e, "Title"), origin: st(e, "Origin") })
        .filter(|u| !u.package.is_empty())
        .collect();
    out.sort_by(|a, b| a.package.cmp(&b.package));
    out
}

pub fn q_services(node: &str) -> Query {
    Query { key: format!("svc:{}", node), path: format!("/nodes/{}/services", enc(node)) }
}

pub fn service_cmd(node: &str, service: &str, cmd: &str) -> Result<Call, String> {
    if !matches!(cmd, "start" | "stop" | "restart" | "reload") {
        return Err(format!("unknown service command '{}'", cmd));
    }
    Ok(Call::new(format!("{} {} on {}", cmd, service, node), Method::Post, format!("/nodes/{}/services/{}/{}", enc(node), enc(service), cmd), vec![]).then(q_services(node)))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Service {
    pub name: String,
    pub desc: String,
    /// running / stopped / ...
    pub state: String,
    /// enabled / disabled / not-found / masked
    pub unit_state: String,
}

pub fn parse_services(v: &Value) -> Vec<Service> {
    let mut out: Vec<Service> = arr(v)
        .iter()
        .map(|e| Service {
            name: { let n = st(e, "service"); if n.is_empty() { st(e, "name") } else { n } },
            desc: st(e, "desc"),
            state: st(e, "state"),
            unit_state: st(e, "unit-state"),
        })
        .filter(|s| !s.name.is_empty())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Services whose stop would cut this console off (or the cluster apart): ask twice.
pub fn critical_service(name: &str) -> bool {
    matches!(name, "pveproxy" | "pvedaemon" | "corosync" | "pve-cluster" | "sshd" | "networking")
}

pub fn q_syslog(node: &str, limit: u32) -> Query {
    Query { key: format!("log:{}", node), path: format!("/nodes/{}/syslog?limit={}", enc(node), limit.clamp(1, 5000)) }
}

/// Syslog lines in order (`[{n, t}]`).
pub fn parse_syslog(v: &Value) -> Vec<String> {
    let mut l: Vec<(u64, String)> = arr(v).iter().map(|e| (e.get("n").and_then(|n| n.as_u64()).unwrap_or(0), st(e, "t"))).collect();
    l.sort_by_key(|x| x.0);
    l.into_iter().map(|x| x.1).filter(|t| t != "no content").collect()
}

pub fn q_certs(node: &str) -> Query {
    Query { key: format!("cert:{}", node), path: format!("/nodes/{}/certificates/info", enc(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CertInfo {
    pub filename: String,
    pub subject: String,
    pub issuer: String,
    pub notafter: u64,
    pub san: Vec<String>,
}

pub fn parse_certs(v: &Value) -> Vec<CertInfo> {
    arr(v)
        .iter()
        .map(|e| CertInfo {
            filename: st(e, "filename"),
            subject: st(e, "subject"),
            issuer: st(e, "issuer"),
            notafter: e.get("notafter").and_then(|n| n.as_u64()).unwrap_or(0),
            san: e.get("san").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        })
        .collect()
}

/// Days until `notafter` (negative = expired).
pub fn days_left(notafter: u64, now: u64) -> i64 {
    (notafter as i64 - now as i64).div_euclid(86400)
}

pub fn task_cancel(upid: &str) -> Result<Call, String> {
    let node = upid_node(upid).ok_or("not a Proxmox task")?;
    Ok(Call::new("Cancel task", Method::Delete, format!("/nodes/{}/tasks/{}", enc(node), enc(upid)), vec![]))
}

// ---------------------------------------------------------------- storage

/// `download-url`: content `iso` or `vztmpl`.
pub fn download_url(node: &str, storage: &str, url: &str, filename: &str, content: &str) -> Result<Call, String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("the URL must start with http:// or https://".into());
    }
    let filename = filename.trim();
    check_media_name(filename, content)?;
    Ok(Call::new(
        format!("Download {} to {}", filename, storage),
        Method::Post,
        format!("/nodes/{}/storage/{}/download-url", enc(node), enc(storage)),
        vec![("url", url.to_string()), ("filename", filename.to_string()), ("content", content.to_string())],
    )
    .timeout(6 * 3600))
}

/// File name accepted by a storage for `iso` / `vztmpl` content.
pub fn check_media_name(filename: &str, content: &str) -> Result<(), String> {
    if filename.is_empty() || filename.contains(['/', '\\']) || filename.starts_with('.') {
        return Err("give a plain file name".into());
    }
    let ok_ext = match content {
        "iso" => filename.ends_with(".iso") || filename.ends_with(".img"),
        "vztmpl" => [".tar.gz", ".tar.xz", ".tar.zst"].iter().any(|e| filename.ends_with(e)),
        _ => return Err("content must be iso or vztmpl".into()),
    };
    if !ok_ext {
        return Err(if content == "iso" { "an ISO image must end in .iso or .img".into() } else { "a container template must end in .tar.gz, .tar.xz or .tar.zst".into() });
    }
    Ok(())
}

/// File name at the end of a URL (query string removed).
pub fn file_name_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    path.rsplit('/').next().unwrap_or("").to_string()
}

// ---------------------------------------------------------------- cluster

pub fn q_replication() -> Query {
    Query { key: "repl".into(), path: "/cluster/replication".into() }
}

pub fn q_replication_status(node: &str) -> Query {
    Query { key: format!("replst:{}", node), path: format!("/nodes/{}/replication", enc(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReplJob {
    /// "<vmid>-<n>"
    pub id: String,
    pub guest: u64,
    pub target: String,
    pub schedule: String,
    pub rate: String,
    pub comment: String,
    pub disabled: bool,
    pub source: String,
}

pub fn parse_replication(v: &Value) -> Vec<ReplJob> {
    let mut out: Vec<ReplJob> = arr(v)
        .iter()
        .map(|e| ReplJob {
            id: st(e, "id"),
            guest: num(e, "guest"),
            target: st(e, "target"),
            schedule: { let s = st(e, "schedule"); if s.is_empty() { "*/15".into() } else { s } },
            rate: st(e, "rate"),
            comment: st(e, "comment"),
            disabled: st(e, "disable") == "1",
            source: st(e, "source"),
        })
        .filter(|j| !j.id.is_empty())
        .collect();
    out.sort_by(|a, b| a.guest.cmp(&b.guest).then_with(|| a.id.cmp(&b.id)));
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReplStatus {
    pub id: String,
    pub last_sync: u64,
    pub next_sync: u64,
    pub fail_count: u64,
    pub error: String,
    pub duration: f64,
}

pub fn parse_replication_status(v: &Value) -> Vec<ReplStatus> {
    arr(v)
        .iter()
        .map(|e| ReplStatus {
            id: st(e, "id"),
            last_sync: num(e, "last_sync"),
            next_sync: num(e, "next_sync"),
            fail_count: num(e, "fail_count"),
            error: st(e, "error"),
            duration: e.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0),
        })
        .collect()
}

/// First free job id `<vmid>-<n>`.
pub fn next_repl_id(jobs: &[ReplJob], vmid: u64) -> String {
    let n = (0..1000).find(|n| !jobs.iter().any(|j| j.id == format!("{}-{}", vmid, n))).unwrap_or(0);
    format!("{}-{}", vmid, n)
}

pub fn replication_create(id: &str, target: &str, schedule: &str, rate_mbps: Option<f64>, comment: &str) -> Result<Call, String> {
    if target.is_empty() {
        return Err("choose the target node".into());
    }
    let mut p: Vec<(&str, String)> = vec![("id", id.to_string()), ("type", "local".into()), ("target", target.to_string())];
    if !schedule.trim().is_empty() {
        p.push(("schedule", schedule.trim().to_string()));
    }
    if let Some(r) = rate_mbps.filter(|r| *r > 0.0) {
        p.push(("rate", format!("{}", r)));
    }
    if !comment.trim().is_empty() {
        p.push(("comment", comment.trim().to_string()));
    }
    Ok(Call::new(format!("Replication job {}", id), Method::Post, "/cluster/replication", p).then(q_replication()))
}

pub fn replication_delete(id: &str) -> Call {
    Call::new(format!("Delete replication job {}", id), Method::Delete, format!("/cluster/replication/{}", enc(id)), vec![]).then(q_replication())
}

pub fn replication_toggle(id: &str, enable: bool) -> Call {
    let p = if enable { vec![("delete", "disable".to_string())] } else { vec![("disable", "1".to_string())] };
    Call::new(format!("Replication job {} {}", id, if enable { "enabled" } else { "disabled" }), Method::Put, format!("/cluster/replication/{}", enc(id)), p).then(q_replication())
}

pub fn replication_run_now(source_node: &str, id: &str) -> Call {
    Call::new(format!("Run replication {}", id), Method::Post, format!("/nodes/{}/replication/{}/schedule_now", enc(source_node), enc(id)), vec![])
        .then(q_replication_status(source_node))
}

pub fn q_pools() -> Query {
    Query { key: "pools".into(), path: "/pools".into() }
}

pub fn q_pool(id: &str) -> Query {
    Query { key: format!("pool:{}", id), path: format!("/pools/{}", enc(id)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResPool {
    pub id: String,
    pub comment: String,
}

pub fn parse_pools(v: &Value) -> Vec<ResPool> {
    let mut out: Vec<ResPool> = arr(v).iter().map(|e| ResPool { id: st(e, "poolid"), comment: st(e, "comment") }).filter(|p| !p.id.is_empty()).collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Members of a pool: (guest vmids, storages).
pub fn parse_pool_members(v: &Value) -> (Vec<u64>, Vec<String>) {
    let mut vms = Vec::new();
    let mut sts = Vec::new();
    for m in v.get("members").map(arr).unwrap_or(&[]) {
        match st(m, "type").as_str() {
            "qemu" | "lxc" => vms.push(num(m, "vmid")),
            "storage" => sts.push(st(m, "storage")),
            _ => {}
        }
    }
    vms.sort_unstable();
    sts.sort();
    (vms, sts)
}

pub fn valid_pool_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

pub fn pool_create(id: &str, comment: &str) -> Result<Call, String> {
    if !valid_pool_id(id) {
        return Err("pool names use letters, digits, '-' and '_'".into());
    }
    let mut p = vec![("poolid", id.to_string())];
    if !comment.trim().is_empty() {
        p.push(("comment", comment.trim().to_string()));
    }
    Ok(Call::new(format!("New pool {}", id), Method::Post, "/pools", p).then(q_pools()))
}

pub fn pool_delete(id: &str) -> Call {
    Call::new(format!("Delete pool {}", id), Method::Delete, format!("/pools/{}", enc(id)), vec![]).then(q_pools())
}

/// Add (`remove` = false) or remove a guest.
pub fn pool_member(id: &str, vmid: u64, remove: bool) -> Call {
    let mut p = vec![("vms", vmid.to_string())];
    if remove {
        p.push(("delete", "1".into()));
    }
    Call::new(format!("{} {} {} pool {}", if remove { "Remove" } else { "Add" }, vmid, if remove { "from" } else { "to" }, id), Method::Put, format!("/pools/{}", enc(id)), p)
        .then(q_pool(id))
}

pub fn q_ceph() -> Query {
    Query { key: "ceph".into(), path: "/cluster/ceph/status".into() }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CephStatus {
    /// HEALTH_OK / HEALTH_WARN / HEALTH_ERR
    pub health: String,
    /// (check name, severity, message)
    pub checks: Vec<(String, String, String)>,
    pub osds: u64,
    pub osds_up: u64,
    pub osds_in: u64,
    pub bytes_used: u64,
    pub bytes_total: u64,
    pub pgs: u64,
    pub monitors: u64,
}

pub fn parse_ceph(v: &Value) -> CephStatus {
    let h = v.get("health").cloned().unwrap_or(Value::Null);
    let mut checks: Vec<(String, String, String)> = h
        .get("checks")
        .and_then(|c| c.as_object())
        .map(|o| {
            o.iter()
                .map(|(k, c)| (k.clone(), st(c, "severity"), c.get("summary").map(|s| st(s, "message")).unwrap_or_default()))
                .collect()
        })
        .unwrap_or_default();
    checks.sort();
    // Older Ceph nests the OSD map once more
    let osd = v.get("osdmap").map(|o| o.get("osdmap").cloned().unwrap_or_else(|| o.clone())).unwrap_or(Value::Null);
    let pg = v.get("pgmap").cloned().unwrap_or(Value::Null);
    CephStatus {
        health: st(&h, "status"),
        checks,
        osds: num(&osd, "num_osds"),
        osds_up: num(&osd, "num_up_osds"),
        osds_in: num(&osd, "num_in_osds"),
        bytes_used: num(&pg, "bytes_used"),
        bytes_total: num(&pg, "bytes_total"),
        pgs: num(&pg, "num_pgs"),
        monitors: v.get("monmap").and_then(|m| m.get("mons")).and_then(|m| m.as_array()).map(|a| a.len() as u64).unwrap_or(0),
    }
}

// ---------------------------------------------------------------- helpers

pub(crate) fn arr(v: &Value) -> &[Value] {
    v.as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

pub(crate) fn st(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn num(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guest_tags_call() {
        let c = set_tags("pve1", "qemu", 100, &["prod".into(), "web".into()]).unwrap();
        assert_eq!((c.method, c.path.as_str()), (Method::Put, "/nodes/pve1/qemu/100/config"));
        assert_eq!(c.params, vec![("tags".to_string(), "prod;web".to_string())]);
        let c = set_tags("pve1", "lxc", 101, &[]).unwrap();
        assert_eq!(c.params, vec![("delete".to_string(), "tags".to_string())]);
        assert!(set_tags("pve1", "qemu", 100, &["a b".into()]).is_err());
        assert_eq!(parse_tags("prod;Web;;x"), vec!["prod", "web", "x"]);
    }

    #[test]
    fn upid() {
        assert_eq!(upid_node("UPID:pve1:0000A1B2:0012:6560:qmstart:100:root@pam:"), Some("pve1"));
        assert_eq!(upid_node("OpaqueRef:x"), None);
        let c = task_cancel("UPID:pve 2:1:2:3:vzdump::root@pam:").unwrap();
        assert_eq!(c.method, Method::Delete);
        assert_eq!(c.path, "/nodes/pve%202/tasks/UPID%3Apve%202%3A1%3A2%3A3%3Avzdump%3A%3Aroot%40pam%3A");
        assert!(task_cancel("x").is_err());
    }

    #[test]
    fn guest_calls() {
        let d = delete_guest("pve1", "lxc", 200);
        assert_eq!(d.path, "/nodes/pve1/lxc/200?purge=1&destroy-unreferenced-disks=1");
        assert_eq!(d.method, Method::Delete);
        assert_eq!(convert_to_template("pve1", "qemu", 100).path, "/nodes/pve1/qemu/100/template");
        let m = move_disk("pve1", "lxc", 200, "rootfs", "ceph", true);
        assert_eq!(m.path, "/nodes/pve1/lxc/200/move_volume");
        assert_eq!(m.param("volume"), Some("rootfs"));
        assert_eq!(m.param("delete"), Some("1"));
        let m = move_disk("pve1", "qemu", 100, "scsi0", "ceph", false);
        assert_eq!((m.path.as_str(), m.param("disk")), ("/nodes/pve1/qemu/100/move_disk", Some("scsi0")));
        let s = snapshot_description("pve1", "qemu", 100, "before upd", "x");
        assert_eq!(s.path, "/nodes/pve1/qemu/100/snapshot/before%20upd/config");
    }

    #[test]
    fn clone_params() {
        let base = CloneSpec { node: "pve1".into(), kind: "qemu".into(), vmid: 100, newid: 150, name: "web-2".into(), full: true, ..Default::default() };
        let c = clone(&base).unwrap();
        assert_eq!(c.path, "/nodes/pve1/qemu/100/clone");
        assert_eq!(c.param("name"), Some("web-2"));
        assert_eq!(c.param("full"), Some("1"));
        assert_eq!(c.param("target"), None);
        let ct = CloneSpec { kind: "lxc".into(), target: "pve2".into(), storage: "local-lvm".into(), snapname: "s1".into(), ..base.clone() };
        let c = clone(&ct).unwrap();
        assert_eq!((c.param("hostname"), c.param("target"), c.param("storage"), c.param("snapname")), (Some("web-2"), Some("pve2"), Some("local-lvm"), Some("s1")));
        let linked = CloneSpec { full: false, storage: "x".into(), ..base.clone() };
        assert_eq!(clone(&linked).unwrap().param("storage"), None);
        assert!(clone(&CloneSpec { newid: 100, ..base.clone() }).is_err());
        assert!(clone(&CloneSpec { newid: 5, ..base.clone() }).is_err());
        assert!(clone(&CloneSpec { name: "bad name".into(), ..base }).is_err());
        assert!(valid_dns_name("a-1.lan") && !valid_dns_name("-a") && !valid_dns_name("a..b"));
    }

    #[test]
    fn options_round_trip() {
        let cfg = json!({"onboot": 1, "protection": "1", "tags": "Prod;web web", "startup": "order=2,up=30"});
        let o = GuestOptions::from_config(&cfg);
        assert!(o.onboot && o.protection);
        assert_eq!(o.tags, vec!["prod", "web"]);
        assert_eq!((o.order, o.up, o.down), (Some(2), Some(30), None));
        assert_eq!(o.startup(), "order=2,up=30");
        let c = set_options("pve1", "qemu", 100, &o).unwrap();
        assert_eq!(c.method, Method::Put);
        assert_eq!(c.param("tags"), Some("prod;web"));
        assert_eq!(c.param("delete"), None);
        let c = set_options("pve1", "qemu", 100, &GuestOptions::default()).unwrap();
        assert_eq!(c.param("delete"), Some("tags,startup"));
        assert_eq!(c.param("onboot"), Some("0"));
        assert!(set_options("pve1", "qemu", 100, &GuestOptions { tags: vec!["a b".into()], ..Default::default() }).is_err());
        assert_eq!(GuestOptions::from_config(&json!({"startup": "3"})).order, Some(3));
    }

    #[test]
    fn disks_to_move() {
        let cfg = json!({
            "scsi0": "local-lvm:vm-100-disk-0,size=32G", "ide2": "local:iso/x.iso,media=cdrom", "efidisk0": "local-lvm:vm-100-disk-1,size=4M",
            "unused0": "local-lvm:vm-100-disk-2", "scsihw": "virtio-scsi-single", "sata1": "/dev/disk/by-id/ata-X", "net0": "virtio,bridge=vmbr0"
        });
        let d: Vec<String> = movable_disks("qemu", &cfg).into_iter().map(|x| x.0).collect();
        assert_eq!(d, vec!["efidisk0", "scsi0"]);
        let ct = json!({"rootfs": "local-lvm:vm-200-disk-0,size=8G", "mp0": "local-lvm:vm-200-disk-1,mp=/srv", "mp1": "/host/dir,mp=/data"});
        let d: Vec<String> = movable_disks("lxc", &ct).into_iter().map(|x| x.0).collect();
        assert_eq!(d, vec!["mp0", "rootfs"]);
    }

    #[test]
    fn firewall() {
        let rules = parse_fw_rules(&json!([
            {"pos": 1, "type": "in", "action": "ACCEPT", "enable": 1, "proto": "tcp", "dport": "22"},
            {"pos": 0, "type": "in", "action": "ACCEPT", "macro": "Ping"}
        ]));
        assert_eq!(rules[0].macro_, "Ping");
        assert!(!rules[0].enable && rules[1].enable);
        let base = guest_fw_base("pve1", "qemu", 100);
        assert_eq!(base, "/nodes/pve1/qemu/100/firewall");
        let r = FwRule { dir: "in".into(), action: "ACCEPT".into(), proto: "tcp".into(), dport: "443".into(), enable: true, ..Default::default() };
        let c = fw_rule_add(&base, &r).unwrap();
        assert_eq!((c.path.as_str(), c.param("dport"), c.param("source")), ("/nodes/pve1/qemu/100/firewall/rules", Some("443"), None));
        assert!(fw_rule_add(&base, &FwRule { proto: String::new(), ..r.clone() }).is_err());
        assert!(fw_rule_add(&base, &FwRule { action: "ALLOW".into(), ..r }).is_err());
        assert_eq!(fw_rule_delete(&base, 3).path, "/nodes/pve1/qemu/100/firewall/rules/3");
        assert_eq!(fw_enable(&base, true).param("enable"), Some("1"));
        assert_eq!(q_fw_rules("g:100", &base).key, "g:100:fwrules");
    }

    #[test]
    fn node_data() {
        let u = parse_updates(&json!([{"Package": "pve-manager", "OldVersion": "8.2.2", "Version": "8.2.4", "Title": "PVE manager", "Origin": "Proxmox"}, {"Package": "bash", "Version": "5.2"}]));
        assert_eq!(u[0].package, "bash");
        assert_eq!(u[1].new, "8.2.4");
        let s = parse_services(&json!([{"service": "pveproxy", "name": "pveproxy", "state": "running", "unit-state": "enabled", "desc": "PVE API Proxy"}, {"name": "chrony", "state": "stopped"}]));
        assert_eq!((s[0].name.as_str(), s[1].unit_state.as_str()), ("chrony", "enabled"));
        assert!(service_cmd("pve1", "pveproxy", "rm").is_err());
        let c = service_cmd("pve1", "chrony", "restart").unwrap();
        assert_eq!(c.path, "/nodes/pve1/services/chrony/restart");
        assert_eq!(c.requery, vec![q_services("pve1")]);
        assert!(critical_service("pveproxy") && !critical_service("chrony"));
        assert_eq!(parse_syslog(&json!([{"n": 2, "t": "b"}, {"n": 1, "t": "a"}, {"n": 3, "t": "no content"}])), vec!["a", "b"]);
        assert_eq!(q_syslog("pve1", 0).path, "/nodes/pve1/syslog?limit=1");
        let c = parse_certs(&json!([{"filename": "pveproxy-ssl.pem", "notafter": 1000000, "san": ["pve1.lan"], "subject": "/CN=pve1"}]));
        assert_eq!(c[0].san, vec!["pve1.lan"]);
        assert_eq!(days_left(86400 * 10, 86400 * 3), 7);
        assert_eq!(days_left(0, 1), -1);
        assert_eq!(apt_refresh("pve1").requery, vec![q_updates("pve1")]);
    }

    #[test]
    fn downloads() {
        let c = download_url("pve1", "local", " https://x.org/debian.iso ", "debian.iso", "iso").unwrap();
        assert_eq!((c.param("url"), c.param("content")), (Some("https://x.org/debian.iso"), Some("iso")));
        assert_eq!(c.path, "/nodes/pve1/storage/local/download-url");
        assert!(download_url("pve1", "local", "ftp://x/a.iso", "a.iso", "iso").is_err());
        assert!(download_url("pve1", "local", "https://x/a.iso", "../a.iso", "iso").is_err());
        assert!(download_url("pve1", "local", "https://x/a.zip", "a.zip", "iso").is_err());
        assert!(download_url("pve1", "local", "https://x/t.tar.zst", "t.tar.zst", "vztmpl").is_ok());
        assert_eq!(file_name_of("https://x.org/a/b/deb.iso?x=1"), "deb.iso");
    }

    #[test]
    fn replication() {
        let j = parse_replication(&json!([{"id": "101-0", "guest": 101, "target": "pve2", "schedule": "*/30", "disable": 1}, {"id": "100-0", "guest": "100", "target": "pve3"}]));
        assert_eq!(j[0].id, "100-0");
        assert_eq!(j[0].schedule, "*/15");
        assert!(j[1].disabled);
        assert_eq!(next_repl_id(&j, 100), "100-1");
        assert_eq!(next_repl_id(&j, 102), "102-0");
        let c = replication_create("100-1", "pve2", "*/5", Some(50.0), "").unwrap();
        assert_eq!((c.param("type"), c.param("rate"), c.param("comment")), (Some("local"), Some("50"), None));
        assert!(replication_create("100-1", "", "", None, "").is_err());
        assert_eq!(replication_run_now("pve1", "100-0").path, "/nodes/pve1/replication/100-0/schedule_now");
        assert_eq!(replication_toggle("100-0", true).param("delete"), Some("disable"));
        let s = parse_replication_status(&json!([{"id": "100-0", "last_sync": 50, "fail_count": 2, "error": "boom", "duration": 1.5}]));
        assert_eq!((s[0].fail_count, s[0].error.as_str()), (2, "boom"));
    }

    #[test]
    fn pools() {
        assert_eq!(parse_pools(&json!([{"poolid": "prod", "comment": "x"}, {"poolid": "dev"}]))[0].id, "dev");
        let (v, s) = parse_pool_members(&json!({"members": [{"type": "qemu", "vmid": 101}, {"type": "lxc", "vmid": 100}, {"type": "storage", "storage": "nfs"}]}));
        assert_eq!((v, s), (vec![100, 101], vec!["nfs".to_string()]));
        assert!(pool_create("bad pool", "").is_err());
        assert_eq!(pool_create("prod", " c ").unwrap().param("comment"), Some("c"));
        let m = pool_member("prod", 100, true);
        assert_eq!((m.path.as_str(), m.param("vms"), m.param("delete")), ("/pools/prod", Some("100"), Some("1")));
        assert_eq!(pool_member("prod", 100, false).param("delete"), None);
    }

    #[test]
    fn ceph() {
        let c = parse_ceph(&json!({
            "health": {"status": "HEALTH_WARN", "checks": {"OSD_DOWN": {"severity": "HEALTH_WARN", "summary": {"message": "1 osds down"}}}},
            "osdmap": {"num_osds": 6, "num_up_osds": 5, "num_in_osds": 6},
            "pgmap": {"bytes_used": 100, "bytes_total": 1000, "num_pgs": 128},
            "monmap": {"mons": [{}, {}, {}]}
        }));
        assert_eq!((c.health.as_str(), c.osds, c.osds_up, c.pgs, c.monitors), ("HEALTH_WARN", 6, 5, 128, 3));
        assert_eq!(c.checks[0].2, "1 osds down");
        let old = parse_ceph(&json!({"osdmap": {"osdmap": {"num_osds": 3}}}));
        assert_eq!(old.osds, 3);
    }
}
