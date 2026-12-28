//! XCP-ng / XenServer administration calls beyond the inventory model: alerts,
//! host maintenance and evacuation, XCP-ng updates (`updater.py` plugin),
//! networks / VLANs / bonds, live disk migration, snapshot schedules (VMSS),
//! vApps, RBAC and Active Directory, certificates, USB passthrough, VM options
//! (protection, auto power-on, vTPM, boot order), hardware inventory.
//!
//! The UI builds a [`Query`] (read, answered by `XenEvent::XapiData`) or a
//! [`Call`] (write, answered by `XenEvent::TaskCompleted`) with the builders
//! below, so every method and parameter list is in one place and unit tested.
//! Answers are parsed here as well. The session id is added by the worker.

use serde_json::{json, Value};

/// Read request: one XenAPI method, answered as `XapiData { key, .. }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub key: String,
    pub method: String,
    /// Parameters after the session id
    pub params: Vec<Value>,
}

impl Query {
    pub fn new(key: impl Into<String>, method: &str, params: Vec<Value>) -> Self {
        Query { key: key.into(), method: method.to_string(), params }
    }
}

/// One XenAPI call of a [`Call`]. A string parameter `"$N"` (also nested in a
/// record) is replaced by the result of step N before the call is sent.
#[derive(Clone, PartialEq)]
pub struct Step {
    pub method: String,
    pub params: Vec<Value>,
    /// A failure of this step does not stop the call (cleanup / idempotent removes)
    pub ignore_error: bool,
}

/// Write request: steps run in order; the first failing step stops the call
/// (unless `best_effort`, used to dismiss many alerts).
#[derive(Clone, PartialEq)]
pub struct Call {
    /// Shown in the events ("Evacuate host xcp1", ...)
    pub label: String,
    pub steps: Vec<Step>,
    pub best_effort: bool,
    /// Run, ignoring their errors, when a step fails: they undo the steps before it
    pub undo: Vec<Step>,
    /// Re-read after the call (also after a failure), so the window shows the new state
    pub requery: Vec<Query>,
}

// Parameters can carry Active Directory passwords: never print them.
impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let methods: Vec<&str> = self.steps.iter().map(|s| s.method.as_str()).collect();
        f.debug_struct("XapiCall").field("label", &self.label).field("steps", &methods).finish()
    }
}

impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.method)
    }
}

pub const NULL_REF: &str = "OpaqueRef:NULL";

impl Call {
    pub fn new(label: impl Into<String>) -> Self {
        Call { label: label.into(), steps: Vec::new(), best_effort: false, undo: Vec::new(), requery: Vec::new() }
    }
    pub fn step(mut self, method: &str, params: Vec<Value>) -> Self {
        self.steps.push(Step { method: method.to_string(), params, ignore_error: false });
        self
    }
    /// A step whose failure is ignored
    pub fn try_step(mut self, method: &str, params: Vec<Value>) -> Self {
        self.steps.push(Step { method: method.to_string(), params, ignore_error: true });
        self
    }
    /// A step that runs only if the call fails
    pub fn on_failure(mut self, method: &str, params: Vec<Value>) -> Self {
        self.undo.push(Step { method: method.to_string(), params, ignore_error: true });
        self
    }
    pub fn then(mut self, q: Query) -> Self {
        self.requery.push(q);
        self
    }
    pub(super) fn best_effort(mut self) -> Self {
        self.best_effort = true;
        self
    }
    #[cfg(test)]
    pub(crate) fn methods(&self) -> Vec<&str> {
        self.steps.iter().map(|s| s.method.as_str()).collect()
    }
}

/// Replace `"$N"` strings (anywhere in `v`) with the result of step N.
pub fn substitute(v: &Value, results: &[Value]) -> Value {
    match v {
        Value::String(s) => match s.strip_prefix('$').and_then(|n| n.parse::<usize>().ok()) {
            Some(i) if i < results.len() => results[i].clone(),
            _ => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| substitute(x, results)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), substitute(x, results))).collect()),
        _ => v.clone(),
    }
}

/// Run every step of `call` with `exec(method, params_with_session)`.
/// Returns a short summary, or the error of the failing step.
pub fn run_call(call: &Call, sess: &str, exec: &mut dyn FnMut(&str, Vec<Value>) -> Result<Value, String>) -> Result<String, String> {
    let mut results: Vec<Value> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for st in &call.steps {
        let mut params = vec![Value::String(sess.to_string())];
        params.extend(st.params.iter().map(|p| substitute(p, &results)));
        match exec(&st.method, params) {
            Ok(v) => results.push(v),
            Err(e) => {
                results.push(Value::Null);
                if st.ignore_error {
                    continue;
                }
                if call.best_effort {
                    failed.push(format!("{}: {}", st.method, e));
                    continue;
                }
                for u in &call.undo {
                    let mut params = vec![Value::String(sess.to_string())];
                    params.extend(u.params.iter().cloned());
                    let _ = exec(&u.method, params);
                }
                return Err(format!("{} failed: {}", st.method, e));
            }
        }
    }
    if failed.is_empty() {
        Ok(format!("{} completed", call.label))
    } else {
        Err(format!("{}: {} of {} steps failed ({})", call.label, failed.len(), call.steps.len(), failed.join("; ")))
    }
}

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

// ---------------------------------------------------------------- queries

pub fn q_messages() -> Query {
    Query::new("xapi:messages", "message.get_all_records", vec![])
}
pub fn q_evac_blockers(host: &str) -> Query {
    Query::new(format!("xapi:evac:{}", host), "host.get_vms_which_prevent_evacuation", vec![s(host)])
}
pub fn q_updates(host: &str) -> Query {
    Query::new(format!("xapi:updates:{}", host), "host.call_plugin", vec![s(host), s("updater.py"), s("check_update"), json!({})])
}
pub fn q_dmesg(host: &str) -> Query {
    Query::new(format!("xapi:dmesg:{}", host), "host.dmesg", vec![s(host)])
}
pub fn q_bonds() -> Query {
    Query::new("xapi:bonds", "Bond.get_all_records", vec![])
}
pub fn q_vmss() -> Query {
    Query::new("xapi:vmss", "VMSS.get_all_records", vec![])
}
pub fn q_appliances() -> Query {
    Query::new("xapi:appliances", "VM_appliance.get_all_records", vec![])
}
pub fn q_subjects() -> Query {
    Query::new("xapi:subjects", "subject.get_all_records", vec![])
}
pub fn q_roles() -> Query {
    Query::new("xapi:roles", "role.get_all_records", vec![])
}
pub fn q_auth_type(host: &str) -> Query {
    Query::new("xapi:auth_type", "host.get_external_auth_type", vec![s(host)])
}
pub fn q_auth_domain(host: &str) -> Query {
    Query::new("xapi:auth_domain", "host.get_external_auth_service_name", vec![s(host)])
}
pub fn q_certificates() -> Query {
    Query::new("xapi:certs", "Certificate.get_all_records", vec![])
}
pub fn q_pusbs() -> Query {
    Query::new("xapi:pusb", "PUSB.get_all_records", vec![])
}
pub fn q_vusbs() -> Query {
    Query::new("xapi:vusb", "VUSB.get_all_records", vec![])
}
pub fn q_vm(vm: &str) -> Query {
    Query::new(format!("xapi:vm:{}", vm), "VM.get_record", vec![s(vm)])
}

/// Read-only hardware / advanced tables: (key, method, title)
pub const HARDWARE: [(&str, &str, &str); 5] = [
    ("xapi:hw:pci", "PCI.get_all_records", "PCI devices"),
    ("xapi:hw:pgpu", "PGPU.get_all_records", "Physical GPUs"),
    ("xapi:hw:gpu_group", "GPU_group.get_all_records", "GPU groups"),
    ("xapi:hw:sriov", "network_sriov.get_all_records", "SR-IOV networks"),
    ("xapi:hw:cluster", "Cluster.get_all_records", "Clusters (GFS2)"),
];

pub fn q_hardware(i: usize) -> Query {
    let (k, m, _) = HARDWARE[i];
    Query::new(k, m, vec![])
}

// ---------------------------------------------------------------- host & pool

pub fn restart_toolstack(host: &str, name: &str) -> Call {
    Call::new(format!("Restart toolstack on {}", name)).step("host.restart_agent", vec![s(host)])
}

pub fn evacuate(host: &str, name: &str) -> Call {
    Call::new(format!("Evacuate host {}", name)).step("host.evacuate", vec![s(host)]).then(q_evac_blockers(host))
}

/// XenCenter's "Enter maintenance mode": no new VMs, then migrate the running ones away.
pub fn enter_maintenance(host: &str, name: &str) -> Call {
    Call::new(format!("Enter maintenance mode on {}", name))
        .step("host.disable", vec![s(host)])
        .step("host.evacuate", vec![s(host)])
        .then(q_evac_blockers(host))
}

/// What happens to the running VMs before their host goes down.
#[derive(Clone, Debug, PartialEq)]
pub enum VmsFirst {
    /// Live-migrate them to the other hosts (`host.evacuate`)
    Migrate,
    /// Clean shutdown of these VMs
    ShutDown(Vec<String>),
}

/// Reboot or shut down a host. XAPI accepts it only on a disabled host without running VMs:
/// no new VMs, then the VMs leave, then the host goes down. If a step fails the host is
/// enabled again (when it was before).
pub fn host_power(host: &str, name: &str, reboot: bool, was_enabled: bool, vms: VmsFirst) -> Call {
    let mut c = Call::new(format!("{} host {}", if reboot { "Reboot" } else { "Shut down" }, name));
    if was_enabled {
        c = c.step("host.disable", vec![s(host)]).on_failure("host.enable", vec![s(host)]);
    }
    c = match vms {
        VmsFirst::Migrate => c.step("host.evacuate", vec![s(host)]),
        VmsFirst::ShutDown(refs) => refs.iter().fold(c, |c, vm| c.step("VM.clean_shutdown", vec![s(vm)])),
    };
    c.step(if reboot { "host.reboot" } else { "host.shutdown" }, vec![s(host)])
}

pub fn exit_maintenance(host: &str, name: &str) -> Call {
    Call::new(format!("Exit maintenance mode on {}", name)).step("host.enable", vec![s(host)])
}

pub fn designate_master(host: &str, name: &str) -> Call {
    Call::new(format!("Make {} the pool master", name)).step("pool.designate_new_master", vec![s(host)])
}

/// Install the pending XCP-ng updates of a host (yum through `updater.py`).
pub fn install_updates(host: &str, name: &str) -> Call {
    Call::new(format!("Install updates on {}", name))
        .step("host.call_plugin", vec![s(host), s("updater.py"), s("update"), json!({})])
        .then(q_updates(host))
}

// ---------------------------------------------------------------- alerts

/// Dismiss alerts (each one separately: one already gone does not stop the others).
pub fn dismiss_messages(refs: &[String]) -> Call {
    let mut c = Call::new(if refs.len() == 1 { "Dismiss alert".to_string() } else { format!("Dismiss {} alerts", refs.len()) }).best_effort();
    for r in refs {
        c = c.step("message.destroy", vec![s(r)]);
    }
    c.then(q_messages())
}

// ---------------------------------------------------------------- networks

fn network_record(name: &str, description: &str, mtu: u32) -> Value {
    json!({
        "name_label": name,
        "name_description": description,
        "MTU": mtu,
        // not added to new VMs automatically (as XenCenter does)
        "other_config": { "automatic": "false" },
        "tags": [],
    })
}

/// Internal network (no physical interface).
pub fn create_network(name: &str, description: &str, mtu: u32) -> Call {
    Call::new(format!("Create network '{}'", name)).step("network.create", vec![network_record(name, description, mtu)])
}

/// VLAN `tag` on the device of `pif` on every host of the pool.
pub fn create_vlan(name: &str, description: &str, pif: &str, tag: i64, mtu: u32) -> Call {
    Call::new(format!("Create VLAN {} '{}'", tag, name))
        .step("network.create", vec![network_record(name, description, mtu)])
        .step("pool.create_VLAN_from_PIF", vec![s(pif), s("$0"), json!(tag)])
}

/// Remove a network; its VLAN interfaces (`vlan_pifs`) are removed first.
pub fn destroy_network(net: &str, name: &str, vlan_pifs: &[String]) -> Call {
    let mut c = Call::new(format!("Delete network '{}'", name));
    for p in vlan_pifs {
        let i = c.steps.len();
        c = c
            .try_step("PIF.unplug", vec![s(p)])
            .step("PIF.get_VLAN_master_of", vec![s(p)])
            .step("VLAN.destroy", vec![s(&format!("${}", i + 1))]);
    }
    c.step("network.destroy", vec![s(net)])
}

pub const BOND_MODES: [&str; 3] = ["active-backup", "balance-slb", "lacp"];

/// Bond of `pifs` (all on the same host) on a new network.
pub fn create_bond(name: &str, pifs: &[String], mode: &str, mtu: u32) -> Call {
    Call::new(format!("Create bond '{}' ({})", name, mode))
        .step("network.create", vec![network_record(name, "", mtu)])
        .step("Bond.create", vec![s("$0"), json!(pifs), s(""), s(mode), json!({})])
        .then(q_bonds())
}

pub fn destroy_bond(bond: &str, name: &str) -> Call {
    Call::new(format!("Delete bond '{}'", name)).step("Bond.destroy", vec![s(bond)]).then(q_bonds())
}

// ---------------------------------------------------------------- storage

/// Live migration of a disk of a running VM to another SR of the pool.
pub fn vdi_pool_migrate(vdi: &str, name: &str, sr: &str, sr_name: &str) -> Call {
    Call::new(format!("Move disk '{}' to {}", name, sr_name)).step("VDI.pool_migrate", vec![s(vdi), s(sr), json!({})])
}

/// Full copy of a disk to another SR (the copy is a new, unattached disk).
pub fn vdi_copy(vdi: &str, name: &str, sr: &str, sr_name: &str) -> Call {
    Call::new(format!("Copy disk '{}' to {}", name, sr_name)).step("VDI.copy", vec![s(vdi), s(sr)])
}

// ---------------------------------------------------------------- snapshot schedules (VMSS)

pub const VMSS_TYPES: [&str; 3] = ["snapshot", "checkpoint", "snapshot_with_quiesce"];
pub const VMSS_FREQUENCIES: [&str; 3] = ["hourly", "daily", "weekly"];
pub const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Debug, Clone, PartialEq)]
pub struct VmssSpec {
    pub name: String,
    pub kind: String,
    pub frequency: String,
    pub retained: i64,
    /// Hourly: 0, 15, 30 or 45
    pub minute: u32,
    pub hour: u32,
    /// Weekly: subset of [`WEEKDAYS`]
    pub days: Vec<String>,
    pub vms: Vec<String>,
}

/// The `schedule` map XAPI expects for a frequency.
pub fn vmss_schedule(spec: &VmssSpec) -> Value {
    let min = (spec.minute / 15 * 15).min(45).to_string();
    match spec.frequency.as_str() {
        "hourly" => json!({ "min": min }),
        "daily" => json!({ "hour": spec.hour.min(23).to_string(), "min": min }),
        _ => json!({ "days": spec.days.join(","), "hour": spec.hour.min(23).to_string(), "min": min }),
    }
}

pub fn vmss_validate(spec: &VmssSpec) -> Result<(), String> {
    if spec.name.trim().is_empty() {
        return Err("name required".into());
    }
    if !VMSS_TYPES.contains(&spec.kind.as_str()) || !VMSS_FREQUENCIES.contains(&spec.frequency.as_str()) {
        return Err("unknown type or frequency".into());
    }
    if !(1..=10).contains(&spec.retained) {
        return Err("keep 1 to 10 snapshots".into());
    }
    if spec.frequency == "weekly" && spec.days.is_empty() {
        return Err("choose at least one day".into());
    }
    Ok(())
}

pub fn vmss_create(spec: &VmssSpec) -> Call {
    let rec = json!({
        "name_label": spec.name.trim(),
        "name_description": "",
        "enabled": true,
        "type": spec.kind,
        "retained_snapshots": spec.retained,
        "frequency": spec.frequency,
        "schedule": vmss_schedule(spec),
    });
    let mut c = Call::new(format!("Create snapshot schedule '{}'", spec.name.trim())).step("VMSS.create", vec![rec]);
    for vm in &spec.vms {
        c = c.step("VM.set_snapshot_schedule", vec![s(vm), s("$0")]);
    }
    c.then(q_vmss())
}

pub fn vmss_set_enabled(vmss: &str, name: &str, on: bool) -> Call {
    Call::new(format!("{} snapshot schedule '{}'", if on { "Enable" } else { "Disable" }, name))
        .step("VMSS.set_enabled", vec![s(vmss), json!(on)])
        .then(q_vmss())
}

pub fn vmss_run_now(vmss: &str, name: &str) -> Call {
    Call::new(format!("Run snapshot schedule '{}' now", name)).step("VMSS.snapshot_now", vec![s(vmss)]).then(q_vmss())
}

/// Assign a VM to a schedule (`NULL_REF` = none).
pub fn vmss_assign(vm: &str, vm_name: &str, vmss: &str) -> Call {
    Call::new(format!("Snapshot schedule of {}", vm_name)).step("VM.set_snapshot_schedule", vec![s(vm), s(vmss)]).then(q_vmss())
}

/// Delete a schedule: its VMs are unassigned first (XAPI refuses otherwise).
pub fn vmss_destroy(vmss: &str, name: &str, vms: &[String]) -> Call {
    let mut c = Call::new(format!("Delete snapshot schedule '{}'", name));
    for vm in vms {
        c = c.step("VM.set_snapshot_schedule", vec![s(vm), s(NULL_REF)]);
    }
    c.step("VMSS.destroy", vec![s(vmss)]).then(q_vmss())
}

// ---------------------------------------------------------------- vApps

pub fn appliance_create(name: &str, description: &str, vms: &[String]) -> Call {
    let mut c = Call::new(format!("Create vApp '{}'", name))
        .step("VM_appliance.create", vec![json!({ "name_label": name, "name_description": description })]);
    for vm in vms {
        c = c.step("VM.set_appliance", vec![s(vm), s("$0")]);
    }
    c.then(q_appliances())
}

/// "start", "clean_shutdown" or "hard_shutdown"
pub fn appliance_power(app: &str, name: &str, action: &str) -> Call {
    let params = if action == "start" { vec![s(app), json!(false)] } else { vec![s(app)] };
    Call::new(format!("vApp '{}': {}", name, action.replace('_', " "))).step(&format!("VM_appliance.{}", action), params).then(q_appliances())
}

pub fn appliance_assign(vm: &str, vm_name: &str, app: &str) -> Call {
    Call::new(format!("vApp of {}", vm_name)).step("VM.set_appliance", vec![s(vm), s(app)]).then(q_appliances())
}

pub fn appliance_destroy(app: &str, name: &str, vms: &[String]) -> Call {
    let mut c = Call::new(format!("Delete vApp '{}'", name));
    for vm in vms {
        c = c.step("VM.set_appliance", vec![s(vm), s(NULL_REF)]);
    }
    c.step("VM_appliance.destroy", vec![s(app)]).then(q_appliances())
}

// ---------------------------------------------------------------- access (RBAC / AD)

/// The six XAPI roles, most powerful first.
pub const ROLES: [&str; 6] = ["pool-admin", "pool-operator", "vm-power-admin", "vm-admin", "vm-operator", "read-only"];

fn ad_config(user: &str, pass: &str) -> Value {
    if user.is_empty() {
        json!({})
    } else {
        json!({ "user": user, "pass": pass })
    }
}

/// Join the pool to an Active Directory domain.
pub fn enable_ad(pool: &str, domain: &str, user: &str, pass: &str, ou: &str) -> Call {
    let mut cfg = ad_config(user, pass);
    if !ou.trim().is_empty() {
        cfg["ou"] = s(ou.trim());
    }
    Call::new(format!("Join domain {}", domain))
        .step("pool.enable_external_auth", vec![s(pool), cfg, s(domain), s("AD")])
}

/// Leave the domain (with credentials the computer accounts are disabled in AD too).
pub fn disable_ad(pool: &str, user: &str, pass: &str) -> Call {
    Call::new("Leave Active Directory domain").step("pool.disable_external_auth", vec![s(pool), ad_config(user, pass)])
}

/// Add an AD user or group (DOMAIN\name) with a role.
pub fn add_subject(name: &str, role: &str) -> Call {
    Call::new(format!("Add {} to the pool users", name))
        .step("auth.get_subject_identifier", vec![s(name)])
        .step("subject.create", vec![json!({ "subject_identifier": "$0", "other_config": {} })])
        .step("subject.add_to_roles", vec![s("$1"), s(role)])
        .then(q_subjects())
}

pub fn remove_subject(subject: &str, name: &str) -> Call {
    Call::new(format!("Remove {} from the pool users", name)).step("subject.destroy", vec![s(subject)]).then(q_subjects())
}

/// Replace the roles of a subject with `role`.
pub fn set_subject_role(subject: &str, name: &str, old_roles: &[String], role: &str) -> Call {
    let mut c = Call::new(format!("Role of {}", name));
    for r in old_roles.iter().filter(|r| r.as_str() != role) {
        c = c.step("subject.remove_from_roles", vec![s(subject), s(r)]);
    }
    if !old_roles.iter().any(|r| r == role) {
        c = c.step("subject.add_to_roles", vec![s(subject), s(role)]);
    }
    c.then(q_subjects())
}

// ---------------------------------------------------------------- USB passthrough

pub fn pusb_scan(host: &str, name: &str) -> Call {
    Call::new(format!("Scan USB devices of {}", name)).step("PUSB.scan", vec![s(host)]).then(q_pusbs())
}

pub fn pusb_passthrough(pusb: &str, name: &str, on: bool) -> Call {
    Call::new(format!("{} passthrough of {}", if on { "Enable" } else { "Disable" }, name))
        .step("PUSB.set_passthrough_enabled", vec![s(pusb), json!(on)])
        .then(q_pusbs())
}

/// Attach the USB group of a device to a (halted) VM.
pub fn vusb_create(vm: &str, vm_name: &str, group: &str) -> Call {
    Call::new(format!("Attach USB device to {}", vm_name)).step("VUSB.create", vec![s(vm), s(group), json!({})]).then(q_vusbs())
}

pub fn vusb_destroy(vusb: &str) -> Call {
    Call::new("Detach USB device").try_step("VUSB.unplug", vec![s(vusb)]).step("VUSB.destroy", vec![s(vusb)]).then(q_vusbs())
}

// ---------------------------------------------------------------- VM options

/// Block / allow `VM.destroy` (protection from accidental deletion).
pub fn vm_protection(vm: &str, name: &str, on: bool) -> Call {
    let c = Call::new(format!("{} deletion protection of {}", if on { "Enable" } else { "Disable" }, name));
    let c = c.try_step("VM.remove_from_blocked_operations", vec![s(vm), s("destroy")]);
    let c = if on { c.step("VM.add_to_blocked_operations", vec![s(vm), s("destroy"), s("true")]) } else { c };
    c.then(q_vm(vm))
}

/// Start the VM with its host. The pool flag must be on as well.
pub fn vm_auto_poweron(vm: &str, name: &str, pool: &str, on: bool) -> Call {
    let mut c = Call::new(format!("Auto power-on of {}: {}", name, if on { "on" } else { "off" }))
        .try_step("VM.remove_from_other_config", vec![s(vm), s("auto_poweron")])
        .step("VM.add_to_other_config", vec![s(vm), s("auto_poweron"), s(if on { "true" } else { "false" })]);
    if on {
        c = c
            .try_step("pool.remove_from_other_config", vec![s(pool), s("auto_poweron")])
            .step("pool.add_to_other_config", vec![s(pool), s("auto_poweron"), s("true")]);
    }
    c.then(q_vm(vm))
}

/// HVM boot order: letters c (disk), d (DVD), n (network).
pub fn valid_boot_order(order: &str) -> bool {
    !order.is_empty() && order.len() <= 3 && order.chars().all(|c| matches!(c, 'c' | 'd' | 'n')) && {
        let mut v: Vec<char> = order.chars().collect();
        v.sort_unstable();
        v.dedup();
        v.len() == order.len()
    }
}

pub fn vm_boot_order(vm: &str, name: &str, order: &str) -> Call {
    Call::new(format!("Boot order of {}: {}", name, order))
        .try_step("VM.remove_from_HVM_boot_params", vec![s(vm), s("order")])
        .step("VM.add_to_HVM_boot_params", vec![s(vm), s("order"), s(order)])
        .then(q_vm(vm))
}

pub fn vtpm_add(vm: &str, name: &str) -> Call {
    Call::new(format!("Add vTPM to {}", name)).step("VTPM.create", vec![s(vm), json!(false)]).then(q_vm(vm))
}

pub fn vtpm_remove(vtpm: &str, vm: &str, name: &str) -> Call {
    Call::new(format!("Remove vTPM of {}", name)).step("VTPM.destroy", vec![s(vtpm)]).then(q_vm(vm))
}

// ---------------------------------------------------------------- parsers

fn st(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn int(v: &Value, k: &str) -> i64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(x)) => x.parse().unwrap_or(0),
        _ => 0,
    }
}

fn boolean(v: &Value, k: &str) -> bool {
    match v.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(x)) => x == "true",
        _ => false,
    }
}

fn refs(v: &Value, k: &str) -> Vec<String> {
    v.get(k).and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).filter(|r| r != NULL_REF).collect()).unwrap_or_default()
}

fn map(v: &Value, k: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = v
        .get(k)
        .and_then(|m| m.as_object())
        .map(|m| m.iter().map(|(a, b)| (a.clone(), b.as_str().map(String::from).unwrap_or_else(|| b.to_string()))).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn records(v: &Value) -> Vec<(&String, &Value)> {
    v.as_object().map(|m| m.iter().collect()).unwrap_or_default()
}

/// "20261203T10:11:12Z" -> "2026-12-03 10:11"
pub fn fmt_xapi_time(t: &str) -> String {
    let d: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 12 {
        return t.to_string();
    }
    format!("{}-{}-{} {}:{}", &d[0..4], &d[4..6], &d[6..8], &d[8..10], &d[10..12])
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub opaque_ref: String,
    pub name: String,
    /// 1 = critical ... 5 = informational
    pub priority: i64,
    pub class: String,
    pub obj_uuid: String,
    pub timestamp: String,
    pub body: String,
}

impl Message {
    pub fn severity(&self) -> &'static str {
        match self.priority {
            1 => "Critical",
            2 => "Major",
            3 => "Warning",
            4 => "Minor",
            _ => "Info",
        }
    }
}

/// Alerts, newest first.
pub fn messages(v: &Value) -> Vec<Message> {
    let mut out: Vec<Message> = records(v)
        .into_iter()
        .map(|(r, m)| Message {
            opaque_ref: r.clone(),
            name: st(m, "name"),
            priority: int(m, "priority"),
            class: st(m, "cls"),
            obj_uuid: st(m, "obj_uuid"),
            timestamp: st(m, "timestamp"),
            body: st(m, "body"),
        })
        .collect();
    out.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then(a.opaque_ref.cmp(&b.opaque_ref)));
    out
}

/// VMs that cannot be migrated away: (VM ref, reason)
pub fn evac_blockers(v: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = records(v)
        .into_iter()
        .map(|(r, e)| {
            let parts: Vec<String> = e.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            (r.clone(), parts.first().cloned().unwrap_or_default())
        })
        .collect();
    out.sort();
    out
}

/// XML-escaped text of an `Async.*` task result.
pub fn unescape_xml(t: &str) -> String {
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub name: String,
    pub version: String,
    pub description: String,
    pub url: String,
}

/// Answer of `updater.py check_update`: a JSON list of packages (as a string).
pub fn updates(v: &Value) -> Result<Vec<Update>, String> {
    let raw = match v {
        Value::String(t) => unescape_xml(t.trim().trim_start_matches("<value>").trim_end_matches("</value>").trim()),
        other => other.to_string(),
    };
    let parsed: Value = serde_json::from_str(&raw).map_err(|_| format!("unexpected answer from updater.py: {}", raw.chars().take(200).collect::<String>()))?;
    let list = match &parsed {
        Value::Array(a) => a.clone(),
        Value::Object(o) if o.contains_key("error") => return Err(o["error"].to_string()),
        _ => return Err("unexpected answer from updater.py".into()),
    };
    Ok(list
        .iter()
        .map(|p| {
            let ver = st(p, "version");
            let rel = st(p, "release");
            Update {
                name: st(p, "name"),
                version: if rel.is_empty() { ver } else { format!("{}-{}", ver, rel) },
                description: st(p, "description"),
                url: st(p, "url"),
            }
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bond {
    pub opaque_ref: String,
    pub master: String,
    pub slaves: Vec<String>,
    pub mode: String,
}

pub fn bonds(v: &Value) -> Vec<Bond> {
    let mut out: Vec<Bond> =
        records(v).into_iter().map(|(r, b)| Bond { opaque_ref: r.clone(), master: st(b, "master"), slaves: refs(b, "slaves"), mode: st(b, "mode") }).collect();
    out.sort_by(|a, b| a.master.cmp(&b.master));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vmss {
    pub opaque_ref: String,
    pub name: String,
    pub enabled: bool,
    pub kind: String,
    pub frequency: String,
    pub retained: i64,
    pub schedule: Vec<(String, String)>,
    pub last_run: String,
    pub vms: Vec<String>,
}

impl Vmss {
    pub fn when(&self) -> String {
        let g = |k: &str| self.schedule.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone()).unwrap_or_default();
        let min = format!("{:0>2}", g("min"));
        match self.frequency.as_str() {
            "hourly" => format!("every hour at :{}", min),
            "daily" => format!("every day at {}:{}", g("hour"), min),
            _ => format!("{} at {}:{}", g("days"), g("hour"), min),
        }
    }
}

pub fn vmss_list(v: &Value) -> Vec<Vmss> {
    let mut out: Vec<Vmss> = records(v)
        .into_iter()
        .map(|(r, m)| Vmss {
            opaque_ref: r.clone(),
            name: st(m, "name_label"),
            enabled: boolean(m, "enabled"),
            kind: st(m, "type"),
            frequency: st(m, "frequency"),
            retained: int(m, "retained_snapshots"),
            schedule: map(m, "schedule"),
            last_run: st(m, "last_run_time"),
            vms: refs(m, "VMs"),
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Appliance {
    pub opaque_ref: String,
    pub name: String,
    pub description: String,
    pub vms: Vec<String>,
    pub allowed: Vec<String>,
}

pub fn appliances(v: &Value) -> Vec<Appliance> {
    let mut out: Vec<Appliance> = records(v)
        .into_iter()
        .map(|(r, m)| Appliance {
            opaque_ref: r.clone(),
            name: st(m, "name_label"),
            description: st(m, "name_description"),
            vms: refs(m, "VMs"),
            allowed: refs(m, "allowed_operations"),
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    pub opaque_ref: String,
    pub sid: String,
    pub name: String,
    pub is_group: bool,
    pub roles: Vec<String>,
}

pub fn subjects(v: &Value) -> Vec<Subject> {
    let mut out: Vec<Subject> = records(v)
        .into_iter()
        .map(|(r, m)| {
            let oc = map(m, "other_config");
            let g = |k: &str| oc.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone()).unwrap_or_default();
            let sid = st(m, "subject_identifier");
            let name = g("subject-name");
            Subject {
                opaque_ref: r.clone(),
                name: if name.is_empty() { sid.clone() } else { name },
                sid,
                is_group: g("subject-is-group") == "true",
                roles: refs(m, "roles"),
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// The six RBAC roles: (name, ref), in [`ROLES`] order (permissions are skipped).
pub fn roles(v: &Value) -> Vec<(String, String)> {
    let found: Vec<(String, String)> = records(v).into_iter().map(|(r, m)| (st(m, "name_label"), r.clone())).collect();
    ROLES.iter().filter_map(|n| found.iter().find(|(name, _)| name == n).cloned()).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Certificate {
    pub name: String,
    pub kind: String,
    pub host: String,
    pub not_before: String,
    pub not_after: String,
    pub fingerprint: String,
}

impl Certificate {
    /// Days until expiry, from `now` (unix seconds)
    pub fn days_left(&self, now: i64) -> Option<i64> {
        super::parse_xapi_datetime(&self.not_after).map(|t| (t - now).div_euclid(86_400))
    }
}

pub fn certificates(v: &Value) -> Vec<Certificate> {
    let mut out: Vec<Certificate> = records(v)
        .into_iter()
        .map(|(_, m)| {
            let fp = st(m, "fingerprint_sha256");
            Certificate {
                name: st(m, "name"),
                kind: st(m, "type"),
                host: st(m, "host"),
                not_before: st(m, "not_before"),
                not_after: st(m, "not_after"),
                fingerprint: if fp.is_empty() { st(m, "fingerprint") } else { fp },
            }
        })
        .collect();
    out.sort_by(|a, b| a.not_after.cmp(&b.not_after));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pusb {
    pub opaque_ref: String,
    pub host: String,
    pub group: String,
    pub path: String,
    pub description: String,
    pub passthrough: bool,
}

pub fn pusbs(v: &Value) -> Vec<Pusb> {
    let mut out: Vec<Pusb> = records(v)
        .into_iter()
        .map(|(r, m)| {
            let mut desc = format!("{} {}", st(m, "vendor_desc"), st(m, "product_desc")).trim().to_string();
            if desc.is_empty() {
                desc = format!("{}:{}", st(m, "vendor_id"), st(m, "product_id"));
            }
            Pusb {
                opaque_ref: r.clone(),
                host: st(m, "host"),
                group: st(m, "USB_group"),
                path: st(m, "path"),
                description: desc,
                passthrough: boolean(m, "passthrough_enabled"),
            }
        })
        .collect();
    out.sort_by(|a, b| (a.host.as_str(), a.path.as_str()).cmp(&(b.host.as_str(), b.path.as_str())));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vusb {
    pub opaque_ref: String,
    pub vm: String,
    pub group: String,
    pub attached: bool,
}

pub fn vusbs(v: &Value) -> Vec<Vusb> {
    let mut out: Vec<Vusb> = records(v)
        .into_iter()
        .map(|(r, m)| Vusb { opaque_ref: r.clone(), vm: st(m, "VM"), group: st(m, "USB_group"), attached: boolean(m, "currently_attached") })
        .collect();
    out.sort_by(|a, b| a.vm.cmp(&b.vm));
    out
}

/// Options of one VM (from `VM.get_record`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VmOptions {
    pub protected: bool,
    pub auto_poweron: bool,
    pub boot_order: String,
    pub vtpms: Vec<String>,
    pub uefi: bool,
    pub power_state: String,
}

pub fn vm_options(v: &Value) -> VmOptions {
    let blocked = map(v, "blocked_operations");
    let oc = map(v, "other_config");
    let boot = map(v, "HVM_boot_params");
    let g = |m: &[(String, String)], k: &str| m.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
    VmOptions {
        protected: g(&blocked, "destroy").is_some(),
        auto_poweron: g(&oc, "auto_poweron").as_deref() == Some("true"),
        boot_order: g(&boot, "order").unwrap_or_default(),
        vtpms: refs(v, "VTPMs"),
        uefi: g(&boot, "firmware").as_deref() == Some("uefi"),
        power_state: st(v, "power_state"),
    }
}

/// Generic table of `get_all_records`: the given fields, one row per record.
pub fn table(v: &Value, fields: &[&str]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = records(v)
        .into_iter()
        .map(|(_, m)| {
            fields
                .iter()
                .map(|f| match m.get(*f) {
                    Some(Value::Array(a)) => format!("{} item(s)", a.len()),
                    Some(Value::Object(o)) => o.iter().map(|(k, x)| format!("{}={}", k, x.as_str().unwrap_or(""))).collect::<Vec<_>>().join(", "),
                    _ => st(m, f),
                })
                .collect()
        })
        .collect();
    out.sort();
    out
}

/// Columns shown for each [`HARDWARE`] table.
pub fn hardware_fields(i: usize) -> &'static [&'static str] {
    match i {
        0 => &["pci_id", "class_name", "vendor_name", "device_name", "host"],
        1 => &["PCI", "host", "GPU_group", "is_system_display_device", "dom0_access"],
        2 => &["name_label", "GPU_types", "allocation_algorithm", "PGPUs"],
        3 => &["physical_PIF", "logical_PIF", "requires_reboot", "configuration_mode"],
        _ => &["cluster_stack", "pool_auto_join", "token_timeout", "cluster_hosts"],
    }
}

/// Add or remove one tag (`VM`, `host`, `SR`, `network` or `pool` `.add_tags` / `.remove_tags`).
pub fn tag(class: &str, obj_ref: &str, obj_name: &str, tag: &str, add: bool) -> Result<Call, String> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Err("empty tag".into());
    }
    if !matches!(class, "VM" | "host" | "SR" | "network" | "pool") {
        return Err(format!("{} has no tags", class));
    }
    let (verb, method) = if add { ("Add", "add_tags") } else { ("Remove", "remove_tags") };
    Ok(Call::new(format!("{} tag '{}' {} {}", verb, tag, if add { "to" } else { "from" }, obj_name))
        .step(&format!("{}.{}", class, method), vec![s(obj_ref), s(tag)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_add_remove() {
        let c = tag("VM", "OpaqueRef:v", "web", " prod ", true).unwrap();
        assert_eq!(c.methods(), ["VM.add_tags"]);
        assert_eq!(c.steps[0].params, vec![json!("OpaqueRef:v"), json!("prod")]);
        assert_eq!(c.label, "Add tag 'prod' to web");
        let c = tag("SR", "OpaqueRef:s", "nfs", "old", false).unwrap();
        assert_eq!(c.methods(), ["SR.remove_tags"]);
        assert!(tag("VM", "OpaqueRef:v", "web", "  ", true).is_err());
        assert!(tag("VDI", "OpaqueRef:v", "d", "x", true).is_err());
    }

    fn run(c: &Call, answers: Vec<Result<Value, String>>) -> (Result<String, String>, Vec<(String, Vec<Value>)>) {
        let mut seen = Vec::new();
        let mut it = answers.into_iter();
        let r = run_call(c, "S", &mut |m, p| {
            seen.push((m.to_string(), p));
            it.next().unwrap_or(Ok(Value::Null))
        });
        (r, seen)
    }

    #[test]
    fn steps_chain_results() {
        let c = create_vlan("v10", "", "OpaqueRef:pif", 10, 1500);
        assert_eq!(c.methods(), ["network.create", "pool.create_VLAN_from_PIF"]);
        let (r, seen) = run(&c, vec![Ok(json!("OpaqueRef:net")), Ok(json!(["OpaqueRef:p2"]))]);
        assert!(r.is_ok());
        assert_eq!(seen[1].1, vec![json!("S"), json!("OpaqueRef:pif"), json!("OpaqueRef:net"), json!(10)]);
        assert_eq!(seen[0].1[1]["other_config"]["automatic"], "false");
        assert_eq!(seen[0].1[1]["MTU"], 1500);
    }

    #[test]
    fn nested_substitution() {
        let c = add_subject("DOM\\ops", "OpaqueRef:role");
        let (r, seen) = run(&c, vec![Ok(json!("S-1-5-21")), Ok(json!("OpaqueRef:subj")), Ok(Value::Null)]);
        assert!(r.is_ok());
        assert_eq!(seen[1].1[1]["subject_identifier"], "S-1-5-21");
        assert_eq!(seen[2].1, vec![json!("S"), json!("OpaqueRef:subj"), json!("OpaqueRef:role")]);
        // "$9" without such a step stays as is
        assert_eq!(substitute(&json!("$9"), &[]), json!("$9"));
        assert_eq!(substitute(&json!("$x"), &[json!(1)]), json!("$x"));
    }

    #[test]
    fn failure_stops_unless_ignored() {
        let c = vm_boot_order("OpaqueRef:vm", "web", "dc");
        // the remove may fail (no key yet): the add still runs
        let (r, seen) = run(&c, vec![Err("MAP_KEY_NOT_FOUND".into()), Ok(Value::Null)]);
        assert!(r.is_ok());
        assert_eq!(seen.len(), 2);
        let c = enter_maintenance("OpaqueRef:h", "xcp1");
        let (r, seen) = run(&c, vec![Err("HOST_IS_LIVE".into())]);
        assert_eq!(seen.len(), 1);
        assert!(r.unwrap_err().starts_with("host.disable failed"));
    }

    #[test]
    fn host_power_empties_the_host_first() {
        let c = host_power("OpaqueRef:h", "xcp1", true, true, VmsFirst::Migrate);
        assert_eq!(c.methods(), ["host.disable", "host.evacuate", "host.reboot"]);
        let (r, seen) = run(&c, vec![]);
        assert!(r.is_ok());
        assert_eq!(seen.len(), 3, "nothing to undo");
        // a VM that does not shut down: the host stays up and takes VMs again
        let c = host_power("OpaqueRef:h", "xcp1", false, true, VmsFirst::ShutDown(vec!["OpaqueRef:a".into(), "OpaqueRef:b".into()]));
        assert_eq!(c.methods(), ["host.disable", "VM.clean_shutdown", "VM.clean_shutdown", "host.shutdown"]);
        let (r, seen) = run(&c, vec![Ok(Value::Null), Err("VM_MISSING_PV_DRIVERS".into())]);
        assert!(r.unwrap_err().contains("VM_MISSING_PV_DRIVERS"));
        assert_eq!(seen.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["host.disable", "VM.clean_shutdown", "host.enable"]);
        assert_eq!(seen[2].1, vec![json!("S"), json!("OpaqueRef:h")]);
        // already in maintenance: it stays there after a failure
        let c = host_power("OpaqueRef:h", "xcp1", true, false, VmsFirst::ShutDown(vec![]));
        assert_eq!(c.methods(), ["host.reboot"]);
        let (_, seen) = run(&c, vec![Err("HOST_IN_USE".into())]);
        assert_eq!(seen.len(), 1);
    }

    #[test]
    fn best_effort_dismiss() {
        let c = dismiss_messages(&["OpaqueRef:a".into(), "OpaqueRef:b".into(), "OpaqueRef:c".into()]);
        assert_eq!(c.label, "Dismiss 3 alerts");
        let (r, seen) = run(&c, vec![Ok(Value::Null), Err("HANDLE_INVALID".into()), Ok(Value::Null)]);
        assert_eq!(seen.len(), 3);
        assert!(r.unwrap_err().contains("1 of 3"));
        assert_eq!(c.requery, vec![q_messages()]);
    }

    #[test]
    fn destroy_vlan_network() {
        let c = destroy_network("OpaqueRef:n", "v10", &["OpaqueRef:p1".into(), "OpaqueRef:p2".into()]);
        assert_eq!(
            c.methods(),
            ["PIF.unplug", "PIF.get_VLAN_master_of", "VLAN.destroy", "PIF.unplug", "PIF.get_VLAN_master_of", "VLAN.destroy", "network.destroy"]
        );
        let (r, seen) = run(
            &c,
            vec![Ok(Value::Null), Ok(json!("OpaqueRef:vl1")), Ok(Value::Null), Err("x".into()), Ok(json!("OpaqueRef:vl2")), Ok(Value::Null), Ok(Value::Null)],
        );
        assert!(r.is_ok());
        assert_eq!(seen[2].1[1], json!("OpaqueRef:vl1"));
        assert_eq!(seen[5].1[1], json!("OpaqueRef:vl2"));
        assert_eq!(seen[6].1[1], json!("OpaqueRef:n"));
    }

    #[test]
    fn bond_and_vapp_and_vmss() {
        let c = create_bond("bond0", &["OpaqueRef:a".into(), "OpaqueRef:b".into()], "lacp", 9000);
        let (_, seen) = run(&c, vec![Ok(json!("OpaqueRef:net"))]);
        assert_eq!(seen[1].1, vec![json!("S"), json!("OpaqueRef:net"), json!(["OpaqueRef:a", "OpaqueRef:b"]), json!(""), json!("lacp"), json!({})]);

        let c = appliance_power("OpaqueRef:app", "web", "start");
        assert_eq!(c.steps[0].method, "VM_appliance.start");
        assert_eq!(c.steps[0].params, vec![json!("OpaqueRef:app"), json!(false)]);
        assert_eq!(appliance_power("OpaqueRef:app", "web", "clean_shutdown").steps[0].params.len(), 1);
        let c = appliance_destroy("OpaqueRef:app", "web", &["OpaqueRef:vm".into()]);
        assert_eq!(c.methods(), ["VM.set_appliance", "VM_appliance.destroy"]);
        assert_eq!(c.steps[0].params[1], json!(NULL_REF));

        let mut spec = VmssSpec {
            name: "nightly".into(),
            kind: "snapshot".into(),
            frequency: "weekly".into(),
            retained: 7,
            minute: 20,
            hour: 2,
            days: vec!["Monday".into(), "Friday".into()],
            vms: vec!["OpaqueRef:vm".into()],
        };
        assert!(vmss_validate(&spec).is_ok());
        assert_eq!(vmss_schedule(&spec), json!({"days": "Monday,Friday", "hour": "2", "min": "15"}));
        let c = vmss_create(&spec);
        assert_eq!(c.methods(), ["VMSS.create", "VM.set_snapshot_schedule"]);
        assert_eq!(c.steps[0].params[0]["retained_snapshots"], 7);
        assert_eq!(c.steps[1].params[1], json!("$0"));
        spec.frequency = "hourly".into();
        spec.minute = 59;
        assert_eq!(vmss_schedule(&spec), json!({"min": "45"}));
        spec.retained = 0;
        assert!(vmss_validate(&spec).is_err());
        spec.retained = 3;
        spec.frequency = "weekly".into();
        spec.days.clear();
        assert!(vmss_validate(&spec).is_err());
    }

    #[test]
    fn roles_and_subjects() {
        let c = set_subject_role("OpaqueRef:s", "ops", &["OpaqueRef:ro".into()], "OpaqueRef:admin");
        assert_eq!(c.methods(), ["subject.remove_from_roles", "subject.add_to_roles"]);
        let c = set_subject_role("OpaqueRef:s", "ops", &["OpaqueRef:admin".into()], "OpaqueRef:admin");
        assert!(c.steps.is_empty());
        let v = json!({
            "OpaqueRef:1": {"name_label": "read-only"},
            "OpaqueRef:2": {"name_label": "pool-admin"},
            "OpaqueRef:3": {"name_label": "http/get_vncsnapshot"},
        });
        assert_eq!(roles(&v), vec![("pool-admin".to_string(), "OpaqueRef:2".to_string()), ("read-only".to_string(), "OpaqueRef:1".to_string())]);
        let v = json!({"OpaqueRef:s": {"subject_identifier": "S-1", "other_config": {"subject-name": "DOM\\ops", "subject-is-group": "true"}, "roles": ["OpaqueRef:2"]}});
        let s = subjects(&v);
        assert_eq!(s[0].name, "DOM\\ops");
        assert!(s[0].is_group);
        assert_eq!(s[0].roles, vec!["OpaqueRef:2"]);
    }

    #[test]
    fn ad_password_not_in_debug() {
        let c = enable_ad("OpaqueRef:p", "corp.local", "admin", "S3cret!", "OU=Xen");
        let dbg = format!("{:?}", c);
        assert!(!dbg.contains("S3cret"));
        assert!(dbg.contains("pool.enable_external_auth"));
        assert_eq!(c.steps[0].params[1], json!({"user": "admin", "pass": "S3cret!", "ou": "OU=Xen"}));
        assert_eq!(c.steps[0].params[3], json!("AD"));
        assert_eq!(disable_ad("OpaqueRef:p", "", "").steps[0].params[1], json!({}));
    }

    #[test]
    fn parse_messages_newest_first() {
        let v = json!({
            "OpaqueRef:a": {"name": "HA_POOL_OVERCOMMITTED", "priority": "1", "cls": "Pool", "obj_uuid": "u1", "timestamp": "20261201T10:00:00Z", "body": "x"},
            "OpaqueRef:b": {"name": "VM_STARTED", "priority": 5, "cls": "VM", "obj_uuid": "u2", "timestamp": "20261203T08:30:00Z", "body": ""},
        });
        let m = messages(&v);
        assert_eq!(m[0].name, "VM_STARTED");
        assert_eq!(m[0].severity(), "Info");
        assert_eq!(m[1].priority, 1);
        assert_eq!(m[1].severity(), "Critical");
        assert_eq!(fmt_xapi_time(&m[0].timestamp), "2026-12-03 08:30");
        assert_eq!(fmt_xapi_time("bad"), "bad");
    }

    #[test]
    fn parse_updates() {
        let raw = json!("[{&quot;name&quot;: &quot;xapi-core&quot;, &quot;version&quot;: &quot;1.249.36&quot;, &quot;release&quot;: &quot;1.2.xcpng8.2&quot;, &quot;description&quot;: &quot;A &amp; B&quot;, &quot;url&quot;: &quot;&quot;}]");
        let u = updates(&raw).unwrap();
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].version, "1.249.36-1.2.xcpng8.2");
        assert_eq!(u[0].description, "A & B");
        assert_eq!(updates(&json!("<value>[]</value>")).unwrap(), vec![]);
        assert!(updates(&json!("Traceback ...")).is_err());
        assert!(updates(&json!("{\"error\": \"yum lock\"}")).unwrap_err().contains("yum lock"));
    }

    #[test]
    fn parse_blockers_and_vm_options() {
        let v = json!({"OpaqueRef:vm": ["VM_REQUIRES_SR", "OpaqueRef:vm", "OpaqueRef:sr"]});
        assert_eq!(evac_blockers(&v), vec![("OpaqueRef:vm".to_string(), "VM_REQUIRES_SR".to_string())]);
        let v = json!({
            "blocked_operations": {"destroy": "true"},
            "other_config": {"auto_poweron": "true"},
            "HVM_boot_params": {"order": "dc", "firmware": "uefi"},
            "VTPMs": ["OpaqueRef:t"],
            "power_state": "Halted",
        });
        let o = vm_options(&v);
        assert!(o.protected && o.auto_poweron && o.uefi);
        assert_eq!(o.boot_order, "dc");
        assert_eq!(o.vtpms, vec!["OpaqueRef:t"]);
        assert_eq!(vm_options(&json!({})), VmOptions::default());
    }

    #[test]
    fn vm_option_calls() {
        assert_eq!(vm_protection("OpaqueRef:v", "w", true).methods(), ["VM.remove_from_blocked_operations", "VM.add_to_blocked_operations"]);
        assert_eq!(vm_protection("OpaqueRef:v", "w", false).methods(), ["VM.remove_from_blocked_operations"]);
        assert_eq!(vm_auto_poweron("OpaqueRef:v", "w", "OpaqueRef:p", true).steps.len(), 4);
        assert_eq!(vm_auto_poweron("OpaqueRef:v", "w", "OpaqueRef:p", false).steps.len(), 2);
        assert!(valid_boot_order("cdn") && valid_boot_order("dc"));
        assert!(!valid_boot_order("") && !valid_boot_order("cc") && !valid_boot_order("cx") && !valid_boot_order("cdnc"));
        assert_eq!(vtpm_add("OpaqueRef:v", "w").steps[0].params, vec![json!("OpaqueRef:v"), json!(false)]);
        assert_eq!(vusb_destroy("OpaqueRef:u").methods(), ["VUSB.unplug", "VUSB.destroy"]);
        assert_eq!(q_updates("OpaqueRef:h").params, vec![json!("OpaqueRef:h"), json!("updater.py"), json!("check_update"), json!({})]);
    }

    #[test]
    fn parse_other_records() {
        let v = json!({"OpaqueRef:c": {"name": "", "type": "host", "host": "OpaqueRef:h", "not_before": "20250101T00:00:00Z", "not_after": "20270101T00:00:00Z", "fingerprint": "AA"}});
        let c = certificates(&v);
        assert_eq!(c[0].fingerprint, "AA");
        assert_eq!(c[0].days_left(1_798_761_600 - 86_400 * 3), Some(3));
        let v = json!({"OpaqueRef:u": {"host": "OpaqueRef:h", "USB_group": "OpaqueRef:g", "path": "1-2", "vendor_desc": "", "product_desc": "", "vendor_id": "0781", "product_id": "5567", "passthrough_enabled": true}});
        let p = pusbs(&v);
        assert_eq!(p[0].description, "0781:5567");
        assert!(p[0].passthrough);
        let v = json!({"OpaqueRef:x": {"name_label": "daily", "enabled": true, "type": "snapshot", "frequency": "daily", "retained_snapshots": "7", "schedule": {"hour": "1", "min": "5"}, "VMs": ["OpaqueRef:vm", "OpaqueRef:NULL"]}});
        let s = vmss_list(&v);
        assert_eq!(s[0].retained, 7);
        assert_eq!(s[0].vms, vec!["OpaqueRef:vm"]);
        assert_eq!(s[0].when(), "every day at 1:05");
        let t = table(&json!({"OpaqueRef:p": {"pci_id": "0000:00:02.0", "class_name": "VGA", "dependencies": ["a", "b"]}}), &["pci_id", "dependencies", "missing"]);
        assert_eq!(t, vec![vec!["0000:00:02.0".to_string(), "2 item(s)".to_string(), String::new()]]);
        let b = bonds(&json!({"OpaqueRef:b": {"master": "OpaqueRef:m", "slaves": ["OpaqueRef:a"], "mode": "lacp"}}));
        assert_eq!(b[0].mode, "lacp");
    }
}
