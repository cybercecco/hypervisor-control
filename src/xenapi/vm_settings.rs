//! Settings of one VM, as in Xen Orchestra's "Advanced" tab: read from
//! `VM.get_record`, edited in the Properties window, written back as a [`Call`]
//! that holds only what changed. Map keys and values follow xo-server
//! (`xapi/mixins/vm.mjs`), so both tools show the same thing.

use super::admin::{q_vm, Call, NULL_REF};
use serde_json::{json, Value};

pub const DEFAULT_WEIGHT: u32 = 256;
/// `blocked_operations` keys behind each protection switch
const BLOCK_DELETE: &[&str] = &["destroy"];
const BLOCK_SHUTDOWN: &[&str] = &["clean_reboot", "clean_shutdown", "hard_reboot", "hard_shutdown", "pause", "suspend", "shutdown"];
const BLOCK_MIGRATE: &[&str] = &["migrate_send", "pool_migrate"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VmSettings {
    pub name: String,
    pub description: String,
    // CPU
    pub vcpus_max: u32,
    pub vcpus: u32,
    pub cores_per_socket: u32,
    pub weight: u32,
    /// Percent of one physical CPU; 0 = no limit
    pub cap: u32,
    /// Physical CPUs the VM may use ("0,1,4-7"); empty = any
    pub mask: String,
    // start
    pub auto_poweron: bool,
    pub start_delay: u32,
    pub ha_priority: String,
    /// Home server; empty = none
    pub affinity: String,
    // protection
    pub block_delete: bool,
    pub block_shutdown: bool,
    pub block_migrate: bool,
    // boot
    pub boot_order: String,
    pub uefi: bool,
    /// "true", "false", "auto" or empty (not set)
    pub secureboot: String,
    pub pv_args: String,
    // hardware
    /// hvm, pv, pvh...
    pub domain_type: String,
    /// Empty = Realtek RTL8139
    pub nic_type: String,
    pub vga_std: bool,
    /// MiB; 0 = not set
    pub videoram: u32,
    pub nested: bool,
    pub viridian: bool,
    pub vendor_device: bool,
    pub shadow: f64,
    /// Empty = pool default
    pub suspend_sr: String,
}

fn text(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}

fn reference(v: &Value, k: &str) -> String {
    Some(text(v, k)).filter(|r| r != NULL_REF).unwrap_or_default()
}

/// Entry `key` of the map `field`; None when it is not there.
fn entry(v: &Value, field: &str, key: &str) -> Option<String> {
    v.get(field)?.get(key).map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string()))
}

impl VmSettings {
    pub fn parse(v: &Value) -> Self {
        let num = |k: &str| text(v, k).parse::<u32>().ok();
        let on = |f: &str, k: &str| matches!(entry(v, f, k).as_deref(), Some("true") | Some("1"));
        let blocked = |keys: &[&str]| keys.iter().any(|k| entry(v, "blocked_operations", k).is_some());
        let param = |k: &str| entry(v, "VCPUs_params", k).and_then(|x| x.parse::<u32>().ok());
        let vcpus_max = num("VCPUs_max").unwrap_or(1).max(1);
        VmSettings {
            name: text(v, "name_label"),
            description: text(v, "name_description"),
            vcpus_max,
            vcpus: num("VCPUs_at_startup").unwrap_or(vcpus_max).max(1),
            cores_per_socket: entry(v, "platform", "cores-per-socket").and_then(|x| x.parse().ok()).unwrap_or(1).max(1),
            weight: param("weight").unwrap_or(DEFAULT_WEIGHT),
            cap: param("cap").unwrap_or(0),
            mask: entry(v, "VCPUs_params", "mask").unwrap_or_default(),
            auto_poweron: on("other_config", "auto_poweron"),
            start_delay: num("start_delay").unwrap_or(0),
            ha_priority: text(v, "ha_restart_priority"),
            affinity: reference(v, "affinity"),
            block_delete: blocked(BLOCK_DELETE),
            block_shutdown: blocked(BLOCK_SHUTDOWN),
            block_migrate: blocked(BLOCK_MIGRATE),
            boot_order: entry(v, "HVM_boot_params", "order").unwrap_or_default(),
            uefi: entry(v, "HVM_boot_params", "firmware").as_deref() == Some("uefi"),
            secureboot: entry(v, "platform", "secureboot").unwrap_or_default(),
            pv_args: text(v, "PV_args"),
            domain_type: match text(v, "domain_type") {
                // older pools do not have the field: a boot policy means HVM
                t if t.is_empty() || t == "unspecified" => if text(v, "HVM_boot_policy").is_empty() { "pv" } else { "hvm" }.into(),
                t => t,
            },
            nic_type: entry(v, "platform", "nic_type").unwrap_or_default(),
            vga_std: entry(v, "platform", "vga").as_deref() == Some("std"),
            videoram: entry(v, "platform", "videoram").and_then(|x| x.parse().ok()).unwrap_or(0),
            nested: on("platform", "nested-virt") || on("platform", "exp-nested-hvm"),
            viridian: on("platform", "viridian"),
            vendor_device: v.get("has_vendor_device").and_then(Value::as_bool).unwrap_or(false),
            shadow: v.get("HVM_shadow_multiplier").and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse().ok())).unwrap_or(1.0),
            suspend_sr: reference(v, "suspend_SR"),
        }
    }

    pub fn sockets(&self) -> u32 {
        (self.vcpus_max / self.cores_per_socket.max(1)).max(1)
    }

    /// Set the topology. The VM keeps using every vCPU if it did before.
    pub fn set_topology(&mut self, sockets: u32, cores: u32) {
        let all = self.vcpus >= self.vcpus_max;
        self.cores_per_socket = cores.max(1);
        self.vcpus_max = sockets.max(1) * self.cores_per_socket;
        self.vcpus = if all { self.vcpus_max } else { self.vcpus.min(self.vcpus_max) };
    }

    /// Why these settings cannot be saved.
    pub fn problem(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            Some("The name is empty.")
        } else if self.vcpus < 1 || self.vcpus > self.vcpus_max {
            Some("The active vCPUs must be between 1 and the maximum.")
        } else if expand_mask(&self.mask).is_none() {
            Some("CPU mask: write CPU numbers, for example 0,1,4-7.")
        } else if !self.boot_order.is_empty() && !super::admin::valid_boot_order(&self.boot_order) {
            Some("Boot order: use c, d and n once each.")
        } else {
            None
        }
    }
}

/// "0,1,4-6" as Xen wants it ("0,1,4,5,6"). None = not a valid list.
pub fn expand_mask(mask: &str) -> Option<String> {
    let mut out: Vec<u32> = Vec::new();
    for part in mask.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
        if a > b || b > 4095 {
            return None;
        }
        out.extend(a..=b);
    }
    out.sort_unstable();
    out.dedup();
    Some(out.iter().map(u32::to_string).collect::<Vec<_>>().join(","))
}

/// XCP-ng 8.3 renamed the nested virtualization key.
pub fn nested_key(host_version: &str) -> &'static str {
    let mut n = host_version.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).filter_map(|x| x.parse::<u32>().ok());
    match (n.next(), n.next()) {
        (Some(major), Some(minor)) if (major, minor) < (8, 3) => "exp-nested-hvm",
        _ => "nested-virt",
    }
}

/// What the VM and its pool are, besides the settings.
pub struct VmContext<'a> {
    pub vm: &'a str,
    pub pool: &'a str,
    pub running: bool,
    pub host_version: &'a str,
}

/// The calls that turn `old` into `new`; None when nothing changed. Every step
/// is tried, and the ones refused by the server are listed in the answer.
pub fn save(ctx: &VmContext, old: &VmSettings, new: &VmSettings) -> Option<Call> {
    let vm = json!(ctx.vm);
    let mut c = Call::new(format!("Settings of {}", new.name.trim())).best_effort();
    let set = |c: Call, field: &str, v: Value| c.step(&format!("VM.set_{}", field), vec![vm.clone(), v]);
    // XAPI has no "replace" for a map entry: remove (it may not be there), then add
    let put = |c: Call, field: &str, key: &str, v: Option<String>| {
        let c = c.try_step(&format!("VM.remove_from_{}", field), vec![vm.clone(), json!(key)]);
        match v {
            Some(v) => c.step(&format!("VM.add_to_{}", field), vec![vm.clone(), json!(key), json!(v)]),
            None => c,
        }
    };
    let flag = |on: bool| on.then(|| "true".to_string());
    let or_null = |r: &str| json!(if r.is_empty() { NULL_REF } else { r });

    if old.name != new.name {
        c = set(c, "name_label", json!(new.name.trim()));
    }
    if old.description != new.description {
        c = set(c, "name_description", json!(new.description.trim()));
    }

    // startup <= max must hold after every step
    let max = |c: Call| if old.vcpus_max != new.vcpus_max { set(c, "VCPUs_max", json!(new.vcpus_max.to_string())) } else { c };
    let startup = |c: Call| {
        if old.vcpus == new.vcpus {
            return c;
        }
        let c = if ctx.running { set(c, "VCPUs_number_live", json!(new.vcpus.to_string())) } else { c };
        set(c, "VCPUs_at_startup", json!(new.vcpus.to_string()))
    };
    c = if new.vcpus_max >= old.vcpus_max { startup(max(c)) } else { max(startup(c)) };
    if old.cores_per_socket != new.cores_per_socket {
        c = put(c, "platform", "cores-per-socket", Some(new.cores_per_socket.to_string()));
    }
    if old.weight != new.weight {
        c = put(c, "VCPUs_params", "weight", Some(new.weight.to_string()));
    }
    if old.cap != new.cap {
        c = put(c, "VCPUs_params", "cap", (new.cap > 0).then(|| new.cap.to_string()));
    }
    let mask = expand_mask(&new.mask).unwrap_or_default();
    if expand_mask(&old.mask).as_ref() != Some(&mask) {
        c = put(c, "VCPUs_params", "mask", Some(mask).filter(|m| !m.is_empty()));
    }

    if old.auto_poweron != new.auto_poweron {
        c = put(c, "other_config", "auto_poweron", flag(new.auto_poweron));
        if new.auto_poweron {
            // the pool switch must be on as well
            c = c
                .try_step("pool.remove_from_other_config", vec![json!(ctx.pool), json!("auto_poweron")])
                .step("pool.add_to_other_config", vec![json!(ctx.pool), json!("auto_poweron"), json!("true")]);
        }
    }
    if old.start_delay != new.start_delay {
        c = set(c, "start_delay", json!(new.start_delay));
    }
    if old.ha_priority != new.ha_priority {
        c = set(c, "ha_restart_priority", json!(new.ha_priority));
    }
    if old.affinity != new.affinity {
        c = set(c, "affinity", or_null(&new.affinity));
    }

    for (was, is, keys) in [
        (old.block_delete, new.block_delete, BLOCK_DELETE),
        (old.block_shutdown, new.block_shutdown, BLOCK_SHUTDOWN),
        (old.block_migrate, new.block_migrate, BLOCK_MIGRATE),
    ] {
        if was != is {
            c = keys.iter().fold(c, |c, k| put(c, "blocked_operations", k, flag(is)));
        }
    }

    if old.boot_order != new.boot_order {
        c = put(c, "HVM_boot_params", "order", Some(new.boot_order.clone()).filter(|o| !o.is_empty()));
    }
    let mut secureboot = new.secureboot.clone();
    if old.uefi != new.uefi {
        c = put(c, "HVM_boot_params", "firmware", Some(if new.uefi { "uefi" } else { "bios" }.into()));
        c = put(c, "platform", "device-model", Some(format!("qemu-upstream-{}", if new.uefi { "uefi" } else { "compat" })));
        if !new.uefi && !secureboot.is_empty() {
            secureboot = "false".into();
        }
    }
    if old.secureboot != secureboot {
        c = put(c, "platform", "secureboot", Some(secureboot).filter(|x| !x.is_empty()));
    }
    if old.pv_args != new.pv_args {
        c = set(c, "PV_args", json!(new.pv_args));
    }

    if old.nic_type != new.nic_type {
        c = put(c, "platform", "nic_type", Some(new.nic_type.clone()).filter(|x| !x.is_empty()));
    }
    if old.vga_std != new.vga_std {
        c = put(c, "platform", "vga", Some(if new.vga_std { "std" } else { "cirrus" }.into()));
    }
    if old.videoram != new.videoram {
        c = put(c, "platform", "videoram", (new.videoram > 0).then(|| new.videoram.to_string()));
    }
    if old.nested != new.nested {
        let key = nested_key(ctx.host_version);
        let other = if key == "nested-virt" { "exp-nested-hvm" } else { "nested-virt" };
        c = put(put(c, "platform", other, None), "platform", key, flag(new.nested));
    }
    if old.viridian != new.viridian {
        c = put(c, "platform", "viridian", flag(new.viridian));
    }
    if old.vendor_device != new.vendor_device {
        c = set(c, "has_vendor_device", json!(new.vendor_device));
    }
    if old.shadow != new.shadow {
        c = set(c, "HVM_shadow_multiplier", json!(new.shadow));
    }
    if old.suspend_sr != new.suspend_sr {
        c = set(c, "suspend_SR", or_null(&new.suspend_sr));
    }
    (!c.steps.is_empty()).then(|| c.then(q_vm(ctx.vm)))
}

/// Record shown by the debug screenshot runs and used by the tests.
#[cfg(any(test, debug_assertions))]
pub(crate) fn sample_record() -> Value {
    json!({
        "name_label": "web", "name_description": "Front end", "domain_type": "hvm",
        "VCPUs_max": "4", "VCPUs_at_startup": "4", "VCPUs_params": {"weight": "512", "mask": "0,1"},
        "platform": {"cores-per-socket": "2", "vga": "std", "videoram": "8", "viridian": "true", "secureboot": "false"},
        "HVM_boot_params": {"order": "cdn", "firmware": "bios"}, "HVM_boot_policy": "BIOS order",
        "other_config": {"auto_poweron": "true"}, "blocked_operations": {"destroy": "true"},
        "affinity": "OpaqueRef:NULL", "suspend_SR": "OpaqueRef:NULL", "ha_restart_priority": "restart",
        "start_delay": "0", "has_vendor_device": false, "HVM_shadow_multiplier": 1.0, "PV_args": ""
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::sample_record as sample;

    const CTX: VmContext = VmContext { vm: "OpaqueRef:vm", pool: "OpaqueRef:p", running: false, host_version: "XCP-ng 8.3.0" };

    fn change(ctx: &VmContext, f: impl FnOnce(&mut VmSettings)) -> Vec<(String, Vec<Value>)> {
        let old = VmSettings::parse(&sample());
        let mut new = old.clone();
        f(&mut new);
        save(ctx, &old, &new).map(|c| c.steps.into_iter().map(|s| (s.method, s.params)).collect()).unwrap_or_default()
    }

    fn methods(steps: &[(String, Vec<Value>)]) -> Vec<&str> {
        steps.iter().map(|s| s.0.as_str()).collect()
    }

    #[test]
    fn reads_the_record() {
        let s = VmSettings::parse(&sample());
        assert_eq!((s.vcpus_max, s.vcpus, s.cores_per_socket, s.sockets()), (4, 4, 2, 2));
        assert_eq!((s.weight, s.cap, s.mask.as_str()), (512, 0, "0,1"));
        assert!(s.auto_poweron && s.block_delete && !s.block_shutdown && !s.block_migrate);
        assert!(s.vga_std && s.viridian && !s.nested && !s.uefi && s.affinity.is_empty());
        assert_eq!((s.videoram, s.ha_priority.as_str(), s.problem()), (8, "restart", None));
        // nothing set: Xen's defaults
        let d = VmSettings::parse(&json!({"VCPUs_max": "2", "VCPUs_at_startup": "2"}));
        assert_eq!((d.cores_per_socket, d.sockets(), d.weight, d.shadow, d.domain_type.as_str()), (1, 2, 256, 1.0, "pv"));
    }

    #[test]
    fn only_the_changes_are_sent() {
        assert!(change(&CTX, |_| ()).is_empty(), "OK without changes sends nothing");
        let s = change(&CTX, |n| n.weight = 256);
        assert_eq!(methods(&s), ["VM.remove_from_VCPUs_params", "VM.add_to_VCPUs_params"]);
        assert_eq!(s[1].1, vec![json!("OpaqueRef:vm"), json!("weight"), json!("256")]);
        let s = change(&CTX, |n| n.affinity = "OpaqueRef:h".into());
        assert_eq!(s, vec![("VM.set_affinity".to_string(), vec![json!("OpaqueRef:vm"), json!("OpaqueRef:h")])]);
        assert_eq!(methods(&change(&CTX, |n| n.mask = String::new())), ["VM.remove_from_VCPUs_params"]);
        assert!(change(&CTX, |n| n.mask = "0-1".into()).is_empty(), "same CPUs, written differently");
    }

    #[test]
    fn topology_keeps_startup_within_max() {
        let s = change(&CTX, |n| n.set_topology(2, 4));
        assert_eq!(methods(&s), ["VM.set_VCPUs_max", "VM.set_VCPUs_at_startup", "VM.remove_from_platform", "VM.add_to_platform"]);
        assert_eq!((s[0].1[1].clone(), s[3].1[2].clone()), (json!("8"), json!("4")));
        let s = change(&CTX, |n| n.set_topology(1, 2));
        assert_eq!(methods(&s), ["VM.set_VCPUs_at_startup", "VM.set_VCPUs_max"]);
        // running: the active vCPUs change at once
        let s = change(&VmContext { running: true, ..CTX }, |n| n.vcpus = 2);
        assert_eq!(methods(&s), ["VM.set_VCPUs_number_live", "VM.set_VCPUs_at_startup"]);
        let mut n = VmSettings::parse(&sample());
        n.vcpus = 3;
        n.set_topology(4, 2);
        assert_eq!((n.vcpus_max, n.vcpus), (8, 3), "a partial start count is kept");
        n.vcpus = 9;
        assert!(n.problem().is_some());
    }

    #[test]
    fn protections_and_firmware() {
        let s = change(&CTX, |n| n.block_migrate = true);
        assert_eq!(s.iter().filter(|x| x.0 == "VM.add_to_blocked_operations").map(|x| x.1[1].as_str().unwrap()).collect::<Vec<_>>(), ["migrate_send", "pool_migrate"]);
        assert_eq!(methods(&change(&CTX, |n| n.block_delete = false)), ["VM.remove_from_blocked_operations"]);
        let s = change(&CTX, |n| n.uefi = true);
        assert!(s.iter().any(|x| x.1[1..] == [json!("firmware"), json!("uefi")]));
        assert!(s.iter().any(|x| x.1[1..] == [json!("device-model"), json!("qemu-upstream-uefi")]));
    }

    #[test]
    fn nested_key_follows_the_version() {
        assert_eq!(nested_key("XCP-ng 8.2.1"), "exp-nested-hvm");
        assert_eq!(nested_key("XCP-ng 8.3.0 (xen 4.17.4)"), "nested-virt");
        assert_eq!(nested_key(""), "nested-virt");
        let s = change(&VmContext { host_version: "8.2.1", ..CTX }, |n| n.nested = true);
        assert_eq!(s.last().unwrap().1[1..], [json!("exp-nested-hvm"), json!("true")]);
    }

    #[test]
    fn masks() {
        assert_eq!(expand_mask(" 4-6, 0 ,1").as_deref(), Some("0,1,4,5,6"));
        assert_eq!(expand_mask("").as_deref(), Some(""));
        for bad in ["a", "3-1", "1-", "0-99999"] {
            assert!(expand_mask(bad).is_none(), "{bad}");
        }
    }
}
