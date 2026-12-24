//! Proxmox guest calls beyond the basics: hardware (CPU type, firmware,
//! machine, PCI / USB passthrough), cloud-init, QEMU guest agent, unused
//! disks, disk reassignment and remote migration.

use super::admin::{arr, flag, guest_path, num, st, what, Call, Method, Query};
use super::api::enc;
use serde_json::Value;

const HOURS6: u64 = 6 * 3600;

// ---------------------------------------------------------------- hardware

pub const CPU_TYPES: [&str; 8] = ["x86-64-v2-AES", "x86-64-v3", "x86-64-v4", "host", "kvm64", "qemu64", "max", "x86-64-v2"];
pub const VGA_TYPES: [&str; 6] = ["std", "virtio", "qxl", "vmware", "serial0", "none"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hardware {
    /// "" = default (kvm64 / x86-64-v2-AES depending on version)
    pub cpu: String,
    pub sockets: u32,
    pub numa: bool,
    /// seabios / ovmf
    pub bios: String,
    /// "" = i440fx default; q35, pc-q35-8.1, ...
    pub machine: String,
    /// "" = std
    pub vga: String,
    pub agent: bool,
    pub has_efidisk: bool,
    /// (hostpciN / usbN, value)
    pub devices: Vec<(String, String)>,
}

impl Hardware {
    pub fn from_config(cfg: &Value) -> Self {
        let cpu = st(cfg, "cpu");
        let cpu = cpu.split(',').find(|p| !p.contains('=')).map(String::from).unwrap_or_else(|| cpu.split(',').find_map(|p| p.strip_prefix("cputype=")).unwrap_or("").to_string());
        let mut devices: Vec<(String, String)> = cfg
            .as_object()
            .map(|o| o.iter().filter(|(k, _)| is_dev_key(k, "hostpci") || is_dev_key(k, "usb")).map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
            .unwrap_or_default();
        devices.sort();
        Hardware {
            cpu,
            sockets: num(cfg, "sockets").max(1) as u32,
            numa: flag(cfg, "numa"),
            bios: { let b = st(cfg, "bios"); if b.is_empty() { "seabios".into() } else { b } },
            machine: st(cfg, "machine"),
            vga: st(cfg, "vga").split(',').next().unwrap_or("").to_string(),
            agent: super::agent_enabled(cfg),
            has_efidisk: cfg.get("efidisk0").is_some(),
            devices,
        }
    }

    pub fn is_q35(&self) -> bool {
        self.machine.contains("q35")
    }
}

fn is_dev_key(k: &str, prefix: &str) -> bool {
    k.strip_prefix(prefix).map(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)
}

/// First free `<prefix>N` among the given devices.
pub fn free_dev_key(devices: &[(String, String)], prefix: &str, max: u32) -> Option<String> {
    (0..max).map(|i| format!("{}{}", prefix, i)).find(|k| !devices.iter().any(|(d, _)| d == k))
}

/// Write CPU / firmware / machine / display / agent. `efi_storage`: storage for
/// the EFI vars disk when switching to OVMF without one.
pub fn set_hardware(node: &str, vmid: u64, h: &Hardware, efi_storage: &str) -> Result<Call, String> {
    if h.bios == "ovmf" && !h.has_efidisk && efi_storage.is_empty() {
        return Err("UEFI (OVMF) needs an EFI disk: choose the storage for it".into());
    }
    if !h.cpu.is_empty() && !h.cpu.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(format!("invalid CPU type '{}'", h.cpu));
    }
    let mut p: Vec<(&str, String)> = vec![
        ("sockets", h.sockets.max(1).to_string()),
        ("numa", if h.numa { "1" } else { "0" }.into()),
        ("bios", h.bios.clone()),
        ("agent", if h.agent { "1" } else { "0" }.into()),
    ];
    let mut del = Vec::new();
    for (k, v) in [("cpu", &h.cpu), ("machine", &h.machine), ("vga", &h.vga)] {
        if v.is_empty() {
            del.push(k);
        } else {
            p.push((k, v.clone()));
        }
    }
    if h.bios == "ovmf" && !h.has_efidisk {
        p.push(("efidisk0", format!("{}:1,efitype=4m,pre-enrolled-keys=1", efi_storage)));
    }
    if !del.is_empty() {
        p.push(("delete", del.join(",")));
    }
    Ok(Call::new(format!("Hardware of {}", what("qemu", vmid)), Method::Put, format!("{}/config", guest_path(node, "qemu", vmid)), p))
}

/// Turn on the guest agent option (the device appears at the next start of the VM).
pub fn enable_agent(node: &str, vmid: u64) -> Call {
    Call::new(format!("Guest agent option of {}", what("qemu", vmid)), Method::Put, format!("{}/config", guest_path(node, "qemu", vmid)), vec![("agent", "enabled=1".into())])
}

/// Host PCI devices (`/nodes/<n>/hardware/pci`).
pub fn q_pci(node: &str) -> Query {
    Query { key: format!("pci:{}", node), path: format!("/nodes/{}/hardware/pci", enc(node)) }
}

pub fn q_usb(node: &str) -> Query {
    Query { key: format!("usb:{}", node), path: format!("/nodes/{}/hardware/usb", enc(node)) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostDevice {
    /// PCI: 0000:01:00.0, USB: vendor:product
    pub id: String,
    pub name: String,
    /// PCI IOMMU group (-1 = none), USB bus-port
    pub group: String,
    /// vendor:device (PCI) for mappings
    pub vendor_device: String,
}

pub fn parse_pci(v: &Value) -> Vec<HostDevice> {
    let mut out: Vec<HostDevice> = arr(v)
        .iter()
        .filter(|e| !st(e, "class").starts_with("0x0604")) // PCI bridges
        .map(|e| HostDevice {
            id: st(e, "id"),
            name: format!("{} {}", st(e, "vendor_name"), st(e, "device_name")).trim().to_string(),
            group: st(e, "iommugroup"),
            vendor_device: format!("{}:{}", st(e, "vendor").trim_start_matches("0x"), st(e, "device").trim_start_matches("0x")),
        })
        .filter(|d| !d.id.is_empty())
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn parse_usb(v: &Value) -> Vec<HostDevice> {
    let hex = |e: &Value, k: &str| match e.get(k) {
        Some(Value::Number(n)) => format!("{:04x}", n.as_u64().unwrap_or(0)),
        Some(Value::String(s)) => s.trim_start_matches("0x").to_string(),
        _ => String::new(),
    };
    let mut out: Vec<HostDevice> = arr(v)
        .iter()
        .filter(|e| st(e, "class") != "9") // hubs
        .map(|e| {
            let id = format!("{}:{}", hex(e, "vendid"), hex(e, "prodid"));
            HostDevice {
                name: format!("{} {}", st(e, "manufacturer"), st(e, "product")).trim().to_string(),
                group: format!("{}-{}", st(e, "busnum"), st(e, "usbpath")),
                vendor_device: id.clone(),
                id,
            }
        })
        .filter(|d| d.id.len() > 1)
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Add a passthrough device. `source`: PCI address, `vendor:product` for USB,
/// or `mapping=<name>`.
pub fn add_device(node: &str, vmid: u64, key: &str, source: &str, pcie: bool) -> Result<Call, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("choose a device".into());
    }
    let value = if key.starts_with("hostpci") {
        if pcie {
            format!("{},pcie=1", source)
        } else {
            source.to_string()
        }
    } else if source.starts_with("mapping=") || source == "spice" {
        source.to_string()
    } else {
        format!("host={}", source)
    };
    Ok(Call::new(format!("Add {} to {}", key, what("qemu", vmid)), Method::Put, format!("{}/config", guest_path(node, "qemu", vmid)), vec![(key, value)]))
}

pub fn remove_key(node: &str, kind: &str, vmid: u64, key: &str) -> Call {
    Call::new(format!("Remove {} from {}", key, what(kind, vmid)), Method::Put, format!("{}/config", guest_path(node, kind, vmid)), vec![("delete", key.to_string())])
}

// ---------------------------------------------------------------- cloud-init

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CloudInit {
    pub user: String,
    /// Write-only: "" = keep the current one
    pub password: String,
    pub has_password: bool,
    /// One key per line
    pub sshkeys: String,
    /// ipconfig0, e.g. `ip=dhcp` or `ip=10.0.0.5/24,gw=10.0.0.1`
    pub ipconfig0: String,
    pub nameserver: String,
    pub searchdomain: String,
    /// Config key of the cloud-init drive, if any
    pub drive: Option<String>,
}

/// Decode the `%XX` encoding Proxmox uses for `sshkeys`.
pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(x) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(x);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl CloudInit {
    pub fn from_config(cfg: &Value) -> Self {
        let drive = cfg.as_object().and_then(|o| {
            let mut k: Vec<&String> = o.iter().filter(|(_, v)| v.as_str().map(|s| s.contains("cloudinit")).unwrap_or(false)).map(|(k, _)| k).collect();
            k.sort();
            k.first().map(|k| k.to_string())
        });
        CloudInit {
            user: st(cfg, "ciuser"),
            password: String::new(),
            has_password: cfg.get("cipassword").is_some(),
            sshkeys: url_decode(&st(cfg, "sshkeys")),
            ipconfig0: st(cfg, "ipconfig0"),
            nameserver: st(cfg, "nameserver"),
            searchdomain: st(cfg, "searchdomain"),
            drive,
        }
    }
}

pub fn valid_ipconfig(s: &str) -> bool {
    s.is_empty()
        || s.split(',').all(|p| {
            let Some((k, v)) = p.split_once('=') else { return false };
            match k {
                "ip" => v == "dhcp" || (v.contains('/') && v.split('/').next().map(|a| a.parse::<std::net::Ipv4Addr>().is_ok()).unwrap_or(false)),
                "gw" => v.parse::<std::net::Ipv4Addr>().is_ok(),
                "ip6" => v == "dhcp" || v == "auto" || v.contains('/'),
                "gw6" => v.parse::<std::net::Ipv6Addr>().is_ok(),
                _ => false,
            }
        })
}

pub fn set_cloudinit(node: &str, vmid: u64, c: &CloudInit) -> Result<Call, String> {
    if !valid_ipconfig(c.ipconfig0.trim()) {
        return Err("IP config: use ip=dhcp or ip=192.168.1.10/24,gw=192.168.1.1".into());
    }
    let mut p: Vec<(&str, String)> = Vec::new();
    let mut del = Vec::new();
    let keys: String = c.sshkeys.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    for (k, v) in [("ciuser", c.user.trim().to_string()), ("ipconfig0", c.ipconfig0.trim().to_string()), ("nameserver", c.nameserver.trim().to_string()), ("searchdomain", c.searchdomain.trim().to_string())] {
        if v.is_empty() {
            del.push(k);
        } else {
            p.push((k, v));
        }
    }
    if keys.is_empty() {
        del.push("sshkeys");
    } else {
        // Proxmox expects the keys URL-encoded inside the parameter
        p.push(("sshkeys", enc(&keys)));
    }
    if !c.password.is_empty() {
        p.push(("cipassword", c.password.clone()));
    }
    if !del.is_empty() {
        p.push(("delete", del.join(",")));
    }
    Ok(Call::new(format!("Cloud-init of {}", what("qemu", vmid)), Method::Put, format!("{}/config", guest_path(node, "qemu", vmid)), p))
}

/// Add a cloud-init drive on the first free IDE slot.
pub fn add_cloudinit_drive(node: &str, vmid: u64, cfg: &Value, storage: &str) -> Result<Call, String> {
    if storage.is_empty() {
        return Err("choose the storage of the cloud-init drive".into());
    }
    let key = super::free_key(cfg, "ide", 4).ok_or("no free IDE slot")?;
    Ok(Call::new(format!("Cloud-init drive for {}", what("qemu", vmid)), Method::Put, format!("{}/config", guest_path(node, "qemu", vmid)), vec![(key.as_str(), format!("{}:cloudinit", storage))]))
}

/// Regenerate the cloud-init image (PVE 7.2+).
pub fn regenerate_cloudinit(node: &str, vmid: u64) -> Call {
    Call::new(format!("Regenerate cloud-init of {}", what("qemu", vmid)), Method::Put, format!("{}/cloudinit", guest_path(node, "qemu", vmid)), vec![])
}

// ---------------------------------------------------------------- guest agent

pub fn q_agent(node: &str, vmid: u64, cmd: &str) -> Query {
    Query { key: format!("agent:{}:{}", vmid, cmd), path: format!("{}/agent/{}", guest_path(node, "qemu", vmid), cmd) }
}

pub const AGENT_ACTIONS: [(&str, &str); 4] = [("ping", "Ping"), ("fstrim", "Trim filesystems"), ("fsfreeze-freeze", "Freeze filesystems"), ("fsfreeze-thaw", "Thaw filesystems")];

pub fn agent_action(node: &str, vmid: u64, cmd: &str) -> Result<Call, String> {
    if !AGENT_ACTIONS.iter().any(|(c, _)| *c == cmd) && cmd != "fsfreeze-status" {
        return Err(format!("unknown agent command {}", cmd));
    }
    Ok(Call::new(format!("Agent {} on {}", cmd, what("qemu", vmid)), Method::Post, format!("{}/agent/{}", guest_path(node, "qemu", vmid), cmd), vec![])
        .replying(format!("agent:{}:{}", vmid, cmd)))
}

/// Split a command line into arguments (double quotes group words).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// Run a command in the guest; the answer (`{pid}`) arrives as `agent:<vmid>:exec`.
pub fn agent_exec(node: &str, vmid: u64, cmdline: &str) -> Result<Call, String> {
    let args = split_args(cmdline);
    if args.is_empty() {
        return Err("type a command".into());
    }
    let p: Vec<(&str, String)> = args.into_iter().map(|a| ("command", a)).collect();
    Ok(Call::new(format!("Agent exec on {}", what("qemu", vmid)), Method::Post, format!("{}/agent/exec", guest_path(node, "qemu", vmid)), p).replying(format!("agent:{}:exec", vmid)))
}

pub fn q_exec_status(node: &str, vmid: u64, pid: u64) -> Query {
    Query { key: format!("agent:{}:exec-status", vmid), path: format!("{}/agent/exec-status?pid={}", guest_path(node, "qemu", vmid), pid) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExecStatus {
    pub exited: bool,
    pub exitcode: i64,
    pub out: String,
    pub err: String,
}

pub fn parse_exec_status(v: &Value) -> ExecStatus {
    ExecStatus {
        exited: flag(v, "exited"),
        exitcode: v.get("exitcode").and_then(|c| c.as_i64()).unwrap_or(0),
        out: st(v, "out-data"),
        err: st(v, "err-data"),
    }
}

/// `{result: ...}` of an agent answer.
pub fn agent_result(v: &Value) -> &Value {
    v.get("result").unwrap_or(v)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GuestFs {
    pub mountpoint: String,
    pub fstype: String,
    pub used: u64,
    pub total: u64,
}

pub fn parse_fsinfo(v: &Value) -> Vec<GuestFs> {
    let mut out: Vec<GuestFs> = arr(agent_result(v))
        .iter()
        .map(|e| GuestFs { mountpoint: st(e, "mountpoint"), fstype: st(e, "type"), used: num(e, "used-bytes"), total: num(e, "total-bytes") })
        .filter(|f| f.total > 0)
        .collect();
    out.sort_by(|a, b| a.mountpoint.cmp(&b.mountpoint));
    out.dedup_by(|a, b| a.mountpoint == b.mountpoint);
    out
}

// ---------------------------------------------------------------- disks

/// `unusedN` entries of a configuration.
pub fn unused_disks(cfg: &Value) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = cfg
        .as_object()
        .map(|o| o.iter().filter(|(k, _)| is_dev_key(k, "unused")).map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Destroy an unused disk (VM: `unlink` with force; container: remove the entry
/// and destroy the volume via the storage).
pub fn destroy_unused(node: &str, kind: &str, vmid: u64, key: &str, volid: &str) -> Call {
    if kind == "lxc" {
        let storage = volid.split(':').next().unwrap_or("");
        Call::new(
            format!("Destroy {} of {}", key, what(kind, vmid)),
            Method::Delete,
            format!("/nodes/{}/storage/{}/content/{}", enc(node), enc(storage), enc(volid)),
            vec![],
        )
    } else {
        Call::new(format!("Destroy {} of {}", key, what(kind, vmid)), Method::Put, format!("{}/unlink", guest_path(node, kind, vmid)), vec![("idlist", key.to_string()), ("force", "1".into())])
    }
}

/// Give a disk to another guest of the same node.
pub fn reassign_disk(node: &str, kind: &str, vmid: u64, disk: &str, target_vmid: u64, target_key: &str) -> Result<Call, String> {
    if target_vmid == vmid {
        return Err("choose another guest".into());
    }
    if target_key.is_empty() {
        return Err("choose the slot on the target guest".into());
    }
    let (ep, src, dst) = if kind == "lxc" { ("move_volume", "volume", "target-volume") } else { ("move_disk", "disk", "target-disk") };
    Ok(Call::new(
        format!("Reassign {} of {} to {}", disk, what(kind, vmid), target_vmid),
        Method::Post,
        format!("{}/{}", guest_path(node, kind, vmid), ep),
        vec![(src, disk.to_string()), ("target-vmid", target_vmid.to_string()), (dst, target_key.to_string())],
    ))
}

// ---------------------------------------------------------------- remote migration

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteMigrate {
    /// Host (or host:port) of a node of the target cluster
    pub host: String,
    /// `user@realm!tokenid=secret`
    pub token: String,
    /// SHA-256 fingerprint of the target certificate (AA:BB:...)
    pub fingerprint: String,
    pub target_vmid: u64,
    pub storage: String,
    pub bridge: String,
    pub delete_source: bool,
    pub online: bool,
}

pub fn valid_fingerprint(f: &str) -> bool {
    let p: Vec<&str> = f.split(':').collect();
    p.len() == 32 && p.iter().all(|x| x.len() == 2 && x.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn remote_migrate(node: &str, kind: &str, vmid: u64, r: &RemoteMigrate) -> Result<Call, String> {
    let host = r.host.trim();
    if host.is_empty() || host.contains([',', '/', ' ']) {
        return Err("give the address of a node of the target cluster".into());
    }
    let token = r.token.trim();
    let Some((id, secret)) = token.split_once('=') else { return Err("the API token is user@realm!tokenid=secret".into()) };
    if !id.contains('!') || secret.is_empty() {
        return Err("the API token is user@realm!tokenid=secret".into());
    }
    if !valid_fingerprint(r.fingerprint.trim()) {
        return Err("the fingerprint is the SHA-256 of the target certificate (AA:BB:... 32 pairs)".into());
    }
    if r.storage.trim().is_empty() || r.bridge.trim().is_empty() {
        return Err("give the target storage and bridge".into());
    }
    let (h, port) = match host.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.contains(':') => (h, Some(p)),
        _ => (host, None),
    };
    let mut ep = format!("host={},apitoken=PVEAPIToken={},fingerprint={}", h, token, r.fingerprint.trim().to_ascii_uppercase());
    if let Some(p) = port {
        ep.push_str(&format!(",port={}", p));
    }
    let mut p: Vec<(&str, String)> = vec![("target-endpoint", ep), ("target-storage", r.storage.trim().to_string()), ("target-bridge", r.bridge.trim().to_string()), ("delete", if r.delete_source { "1" } else { "0" }.into())];
    if r.target_vmid >= 100 {
        p.push(("target-vmid", r.target_vmid.to_string()));
    }
    if r.online {
        p.push((if kind == "lxc" { "restart" } else { "online" }, "1".into()));
    }
    Ok(Call::new(format!("Remote migration of {}", what(kind, vmid)), Method::Post, format!("{}/remote_migrate", guest_path(node, kind, vmid)), p).timeout(HOURS6 * 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hardware() {
        let cfg = json!({"cpu": "host,flags=+aes", "sockets": 2, "bios": "ovmf", "machine": "q35", "vga": "qxl,memory=32", "agent": "1", "hostpci0": "0000:01:00.0,pcie=1", "usb1": "host=1234:5678", "efidisk0": "x"});
        let h = Hardware::from_config(&cfg);
        assert_eq!((h.cpu.as_str(), h.sockets, h.bios.as_str(), h.vga.as_str()), ("host", 2, "ovmf", "qxl"));
        assert!(h.is_q35() && h.agent && h.has_efidisk);
        assert_eq!(h.devices.len(), 2);
        assert_eq!(free_dev_key(&h.devices, "usb", 5).as_deref(), Some("usb0"));
        assert_eq!(free_dev_key(&h.devices, "hostpci", 16).as_deref(), Some("hostpci1"));
        let c = set_hardware("pve1", 100, &Hardware { machine: String::new(), ..h.clone() }, "").unwrap();
        assert_eq!(c.param("delete"), Some("machine"));
        assert_eq!(c.param("efidisk0"), None);
        let no_efi = Hardware { has_efidisk: false, ..h.clone() };
        assert!(set_hardware("pve1", 100, &no_efi, "").is_err());
        assert_eq!(set_hardware("pve1", 100, &no_efi, "local-lvm").unwrap().param("efidisk0"), Some("local-lvm:1,efitype=4m,pre-enrolled-keys=1"));
        assert_eq!(Hardware::from_config(&json!({})).bios, "seabios");
        assert_eq!(add_device("pve1", 100, "hostpci1", "0000:02:00.0", true).unwrap().param("hostpci1"), Some("0000:02:00.0,pcie=1"));
        assert_eq!(add_device("pve1", 100, "usb0", "1234:abcd", false).unwrap().param("usb0"), Some("host=1234:abcd"));
        assert_eq!(add_device("pve1", 100, "usb0", "mapping=dongle", false).unwrap().param("usb0"), Some("mapping=dongle"));
        assert_eq!(remove_key("pve1", "qemu", 100, "usb0").param("delete"), Some("usb0"));
    }

    #[test]
    fn host_devices() {
        let p = parse_pci(&json!([{"id": "0000:01:00.0", "vendor_name": "NVIDIA", "device_name": "GPU", "iommugroup": 12, "vendor": "0x10de", "device": "0x1b80", "class": "0x030000"}, {"id": "0000:00:01.0", "class": "0x060400"}]));
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].vendor_device.as_str(), p[0].group.as_str()), ("10de:1b80", "12"));
        let u = parse_usb(&json!([{"vendid": "0x0781", "prodid": "0x5581", "product": "Ultra", "manufacturer": "SanDisk", "busnum": 1, "usbpath": "2"}, {"vendid": "0x1d6b", "prodid": "0x0002", "class": 9}]));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].id, "0781:5581");
    }

    #[test]
    fn cloud_init() {
        let cfg = json!({"ciuser": "admin", "sshkeys": "ssh-ed25519%20AAAA%20me%40pc%0A", "ipconfig0": "ip=dhcp", "ide2": "local-lvm:vm-100-cloudinit,media=cdrom", "cipassword": "**********"});
        let c = CloudInit::from_config(&cfg);
        assert_eq!(c.sshkeys, "ssh-ed25519 AAAA me@pc\n");
        assert_eq!(c.drive.as_deref(), Some("ide2"));
        assert!(c.has_password);
        let call = set_cloudinit("pve1", 100, &c).unwrap();
        assert_eq!(call.param("sshkeys"), Some("ssh-ed25519%20AAAA%20me%40pc"));
        assert_eq!(call.param("cipassword"), None);
        assert_eq!(call.param("delete"), Some("nameserver,searchdomain"));
        assert!(valid_ipconfig("ip=10.0.0.5/24,gw=10.0.0.1") && valid_ipconfig("ip=dhcp,ip6=auto") && !valid_ipconfig("10.0.0.5") && !valid_ipconfig("ip=1.2.3.4"));
        assert!(set_cloudinit("pve1", 100, &CloudInit { ipconfig0: "bad".into(), ..c.clone() }).is_err());
        assert_eq!(add_cloudinit_drive("pve1", 100, &json!({"ide2": "x"}), "local-lvm").unwrap().param("ide0"), Some("local-lvm:cloudinit"));
        assert_eq!(url_decode("a%2Fb%"), "a/b%");
        assert_eq!(regenerate_cloudinit("pve1", 100).path, "/nodes/pve1/qemu/100/cloudinit");
    }

    #[test]
    fn agent() {
        assert_eq!(split_args(r#"ls -la "/var/log/my dir" """#), vec!["ls", "-la", "/var/log/my dir", ""]);
        let c = agent_exec("pve1", 100, "uname -a").unwrap();
        assert_eq!(c.params, vec![("command".to_string(), "uname".to_string()), ("command".to_string(), "-a".to_string())]);
        assert_eq!(c.reply.as_deref(), Some("agent:100:exec"));
        assert!(agent_exec("pve1", 100, "  ").is_err());
        assert!(agent_action("pve1", 100, "shutdown").is_err());
        assert_eq!(agent_action("pve1", 100, "fstrim").unwrap().path, "/nodes/pve1/qemu/100/agent/fstrim");
        let s = parse_exec_status(&json!({"exited": 1, "exitcode": 2, "out-data": "x"}));
        assert!(s.exited && s.exitcode == 2 && s.out == "x");
        let f = parse_fsinfo(&json!({"result": [{"mountpoint": "/", "type": "ext4", "used-bytes": 5, "total-bytes": 10}, {"mountpoint": "/", "type": "ext4", "total-bytes": 10}, {"mountpoint": "/proc", "total-bytes": 0}]}));
        assert_eq!(f.len(), 1);
        assert_eq!(q_exec_status("pve1", 100, 42).path, "/nodes/pve1/qemu/100/agent/exec-status?pid=42");
    }

    #[test]
    fn disks() {
        let cfg = json!({"unused1": "local-lvm:vm-100-disk-3", "unused0": "local-lvm:vm-100-disk-2", "scsi0": "x"});
        assert_eq!(unused_disks(&cfg)[0].0, "unused0");
        let d = destroy_unused("pve1", "qemu", 100, "unused0", "local-lvm:vm-100-disk-2");
        assert_eq!((d.path.as_str(), d.param("idlist"), d.param("force")), ("/nodes/pve1/qemu/100/unlink", Some("unused0"), Some("1")));
        let d = destroy_unused("pve1", "lxc", 200, "unused0", "local-lvm:vm-200-disk-1");
        assert_eq!(d.path, "/nodes/pve1/storage/local-lvm/content/local-lvm%3Avm-200-disk-1");
        let r = reassign_disk("pve1", "qemu", 100, "scsi1", 101, "scsi2").unwrap();
        assert_eq!((r.param("target-vmid"), r.param("target-disk")), (Some("101"), Some("scsi2")));
        assert!(reassign_disk("pve1", "qemu", 100, "scsi1", 100, "scsi2").is_err());
        assert_eq!(reassign_disk("pve1", "lxc", 200, "mp0", 201, "mp1").unwrap().param("target-volume"), Some("mp1"));
    }

    #[test]
    fn remote() {
        let fp = vec!["AB"; 32].join(":");
        let r = RemoteMigrate { host: "10.0.0.9:8006".into(), token: "root@pam!mig=s3cr3t".into(), fingerprint: fp.to_lowercase(), storage: "local-lvm".into(), bridge: "vmbr0".into(), online: true, ..Default::default() };
        let c = remote_migrate("pve1", "qemu", 100, &r).unwrap();
        assert_eq!(c.param("target-endpoint"), Some(format!("host=10.0.0.9,apitoken=PVEAPIToken=root@pam!mig=s3cr3t,fingerprint={},port=8006", fp).as_str()));
        assert_eq!((c.param("online"), c.param("target-vmid")), (Some("1"), None));
        assert_eq!(remote_migrate("pve1", "lxc", 200, &r).unwrap().param("restart"), Some("1"));
        assert!(remote_migrate("pve1", "qemu", 100, &RemoteMigrate { token: "nobang=x".into(), ..r.clone() }).is_err());
        assert!(remote_migrate("pve1", "qemu", 100, &RemoteMigrate { fingerprint: "AB:CD".into(), ..r.clone() }).is_err());
        assert!(remote_migrate("pve1", "qemu", 100, &RemoteMigrate { host: "a b".into(), ..r }).is_err());
    }
}
