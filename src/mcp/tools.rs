//! MCP tool catalogue: names, descriptions, input schemas, and which tools
//! change something (those wait for the user's approval in the app).

use serde_json::{json, Value};

pub const INSTRUCTIONS: &str = "inXpire Hypervisor Control: XCP-ng / XenServer pools and Proxmox VE clusters the user has open in the app, plus their Remote (RDP / VNC / SSH) connections. \
Start with list_pools. Pools, VMs and hosts can be named by name, UUID or reference. \
Read tools answer at once. Tools that change something (connecting a pool, opening a Remote session, power, snapshots, migration, maintenance, backups) are queued: the user approves or denies each one in the app, and the call returns when they decide. \
After a change, read recent_events or list_vms to see the result. Credentials are never returned.";

pub struct Tool {
    pub name: &'static str,
    pub write: bool,
    pub description: &'static str,
    schema: fn() -> Value,
}

fn pool_prop() -> Value {
    json!({"type": "string", "description": "Pool / cluster name or UUID (list_pools). Optional when only one pool is open."})
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

pub const TOOLS: &[Tool] = &[
    Tool { name: "list_pools", write: false, description: "Pools / clusters open in the app (type, connection, host and VM counts) and the saved servers not connected.", schema: || obj(json!({}), &[]) },
    Tool {
        name: "list_hosts",
        write: false,
        description: "Hosts (XCP-ng) or nodes (Proxmox) of a pool: state, maintenance, CPU, memory, version, running VMs.",
        schema: || obj(json!({"pool": pool_prop()}), &[]),
    },
    Tool {
        name: "list_vms",
        write: false,
        description: "VMs and containers of a pool, with power state, host, CPU, memory, IP, OS, tags and HA. Filters are optional.",
        schema: || {
            obj(
                json!({
                    "pool": pool_prop(),
                    "query": {"type": "string", "description": "Part of the name, tag, IP or OS"},
                    "power_state": {"type": "string", "enum": ["running", "halted", "paused", "suspended"]},
                    "include_templates": {"type": "boolean"}
                }),
                &[],
            )
        },
    },
    Tool {
        name: "get_vm",
        write: false,
        description: "Details of one VM: disks, network interfaces, snapshots, HA, last backups and its Remote connection.",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string", "description": "VM name, UUID or reference"}}), &["vm"]),
    },
    Tool { name: "list_storage", write: false, description: "Storage repositories / Proxmox storages: type, shared, size, used, free.", schema: || obj(json!({"pool": pool_prop()}), &[]) },
    Tool {
        name: "list_backups",
        write: false,
        description: "Backups of a pool: backup jobs and, per VM, the last run and the restore points (Proxmox backups, or Xen Orchestra for XCP-ng).",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string", "description": "Only this VM"}}), &[]),
    },
    Tool {
        name: "recent_events",
        write: false,
        description: "Latest events and task results of a pool (newest first): use it to see how a requested operation ended.",
        schema: || obj(json!({"pool": pool_prop(), "limit": {"type": "integer", "minimum": 1, "maximum": 200}}), &[]),
    },
    Tool {
        name: "list_remote_connections",
        write: false,
        description: "Remote tab connections (RDP / VNC / SSH): name, protocol, host, port, folder, user name. No passwords or keys.",
        schema: || obj(json!({"query": {"type": "string"}}), &[]),
    },
    Tool {
        name: "connect_pool",
        write: true,
        description: "Connect the app to a saved server (by name or host), with the credentials saved in the app (needs approval).",
        schema: || obj(json!({"server": {"type": "string", "description": "Saved server name or host (list_pools)"}}), &["server"]),
    },
    Tool {
        name: "open_console",
        write: false,
        description: "Show the console of a VM in the app window, for the user.",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string"}}), &["vm"]),
    },
    Tool {
        name: "open_remote",
        write: true,
        description: "Open a Remote tab connection (RDP / VNC / SSH session) in the app window, for the user (needs approval).",
        schema: || obj(json!({"name": {"type": "string", "description": "Connection name or host"}}), &["name"]),
    },
    Tool {
        name: "vm_power",
        write: true,
        description: "Power action on a VM (needs the user's approval in the app).",
        schema: || {
            obj(
                json!({
                    "pool": pool_prop(),
                    "vm": {"type": "string"},
                    "action": {"type": "string", "enum": ["start", "shutdown", "reboot", "force_shutdown", "force_reboot", "suspend", "resume"]}
                }),
                &["vm", "action"],
            )
        },
    },
    Tool {
        name: "vm_snapshot",
        write: true,
        description: "Take a snapshot of a VM (needs approval).",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string"}, "name": {"type": "string"}}), &["vm", "name"]),
    },
    Tool {
        name: "vm_snapshot_revert",
        write: true,
        description: "Revert a VM to one of its snapshots: the current state is lost (needs approval).",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string"}, "snapshot": {"type": "string", "description": "Snapshot name or UUID (get_vm)"}}), &["vm", "snapshot"]),
    },
    Tool {
        name: "vm_snapshot_delete",
        write: true,
        description: "Delete a snapshot of a VM (needs approval).",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string"}, "snapshot": {"type": "string"}}), &["vm", "snapshot"]),
    },
    Tool {
        name: "vm_migrate",
        write: true,
        description: "Live-migrate a VM to another host / node of the same pool (needs approval).",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string"}, "host": {"type": "string", "description": "Target host / node name"}}), &["vm", "host"]),
    },
    Tool {
        name: "host_maintenance",
        write: true,
        description: "Host / node maintenance: enter (disable: no new VMs), exit (enable), reboot or shutdown (needs approval).",
        schema: || {
            obj(
                json!({"pool": pool_prop(), "host": {"type": "string"}, "action": {"type": "string", "enum": ["enter", "exit", "reboot", "shutdown"]}}),
                &["host", "action"],
            )
        },
    },
    Tool {
        name: "backup_run",
        write: true,
        description: "Back up a VM now (needs approval). Proxmox: to `storage` (default: the storage of a backup job that covers the VM). XCP-ng: runs a Xen Orchestra backup job for that VM (`job`, default: a job that covers it).",
        schema: || obj(json!({"pool": pool_prop(), "vm": {"type": "string"}, "storage": {"type": "string"}, "job": {"type": "string", "description": "Xen Orchestra job name or id"}}), &["vm"]),
    },
    Tool {
        name: "refresh",
        write: false,
        description: "Reload the records of a pool from the server.",
        schema: || obj(json!({"pool": pool_prop()}), &[]),
    },
];

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

pub fn list() -> Vec<Value> {
    TOOLS
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": (t.schema)(),
                "annotations": {"readOnlyHint": !t.write, "destructiveHint": matches!(t.name, "vm_snapshot_revert" | "vm_snapshot_delete" | "host_maintenance" | "vm_power")}
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_consistent() {
        let mut names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), TOOLS.len(), "unique names");
        for t in list() {
            assert_eq!(t["inputSchema"]["type"], "object");
        }
        assert!(find("vm_power").unwrap().write && !find("list_vms").unwrap().write);
        assert!(find("connect_pool").unwrap().write && find("open_remote").unwrap().write, "they need the user's approval");
    }
}
