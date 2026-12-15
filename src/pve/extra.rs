//! Proxmox-only data shown by the app (outside the XCP-ng model).

/// A volume on a storage (backup archive, ISO image, container template).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Volume {
    pub volid: String,
    pub node: String,
    pub storage: String,
    pub size: u64,
    pub ctime: u64,
    /// Guest the backup belongs to (0 for ISOs / templates)
    pub vmid: u64,
    pub notes: String,
    pub format: String,
}

/// Scheduled backup job (`/cluster/backup`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackupJob {
    pub id: String,
    pub schedule: String,
    pub storage: String,
    /// "all" or a comma separated vmid list
    pub vmids: String,
    pub enabled: bool,
    pub mode: String,
    pub comment: String,
    /// true = every guest of the cluster
    pub all: bool,
    pub compress: String,
    /// Retention, e.g. "keep-daily=7,keep-weekly=4" ("" = storage default)
    pub prune: String,
}

/// Retention settings (`prune-backups`). All `None` = use the storage setting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Retention {
    pub keep_all: bool,
    pub last: Option<u32>,
    pub hourly: Option<u32>,
    pub daily: Option<u32>,
    pub weekly: Option<u32>,
    pub monthly: Option<u32>,
    pub yearly: Option<u32>,
}

impl Retention {
    pub fn parse(s: &str) -> Self {
        let mut r = Retention::default();
        for kv in s.split(',') {
            let Some((k, v)) = kv.trim().split_once('=') else { continue };
            let n = v.trim().parse::<u32>().ok();
            match k.trim() {
                "keep-all" => r.keep_all = v.trim() == "1",
                "keep-last" => r.last = n,
                "keep-hourly" => r.hourly = n,
                "keep-daily" => r.daily = n,
                "keep-weekly" => r.weekly = n,
                "keep-monthly" => r.monthly = n,
                "keep-yearly" => r.yearly = n,
                _ => {}
            }
        }
        r
    }

    /// "" when nothing is set (the job then follows the storage retention).
    pub fn format(&self) -> String {
        if self.keep_all {
            return "keep-all=1".into();
        }
        [("keep-last", self.last), ("keep-hourly", self.hourly), ("keep-daily", self.daily), ("keep-weekly", self.weekly), ("keep-monthly", self.monthly), ("keep-yearly", self.yearly)]
            .iter()
            .filter_map(|(k, v)| v.filter(|n| *n > 0).map(|n| format!("{}={}", k, n)))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Human summary for the jobs list.
    pub fn describe(&self) -> String {
        let f = self.format();
        if f.is_empty() {
            "storage default".into()
        } else if self.keep_all {
            "keep all".into()
        } else {
            f.replace("keep-", "").replace(',', ", ")
        }
    }
}

/// An entry of a backup being browsed (`file-restore/list`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileEntry {
    pub name: String,
    /// Opaque path for the next list / download call (base64, as given by Proxmox)
    pub filepath: String,
    /// d = directory, f = file, l = link, v = virtual (disk image / partition)
    pub kind: String,
    /// false = can be opened (listed)
    pub leaf: bool,
    pub size: u64,
    pub mtime: u64,
}

impl FileEntry {
    pub fn is_dir(&self) -> bool {
        !self.leaf
    }
}

/// Parse a `file-restore/list` answer.
pub fn parse_file_list(v: &serde_json::Value) -> Vec<FileEntry> {
    let s = |e: &serde_json::Value, k: &str| e.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let u = |e: &serde_json::Value, k: &str| e.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let mut out: Vec<FileEntry> = v
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .map(|e| FileEntry {
            name: s(e, "text"),
            filepath: s(e, "filepath"),
            kind: s(e, "type"),
            leaf: e.get("leaf").map(|l| l.as_bool().unwrap_or(l.as_u64() == Some(1))).unwrap_or(true),
            size: u(e, "size"),
            mtime: u(e, "mtime"),
        })
        .filter(|e| !e.filepath.is_empty())
        .collect();
    // directories first, then by name
    out.sort_by(|a, b| b.is_dir().cmp(&a.is_dir()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Settings of a backup job to create or update (`/cluster/backup`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobSpec {
    /// None = new job
    pub id: Option<String>,
    pub enabled: bool,
    pub schedule: String,
    pub storage: String,
    pub all: bool,
    pub vmids: Vec<u64>,
    pub mode: String,
    pub compress: String,
    pub retention: Retention,
    pub comment: String,
}

impl JobSpec {
    /// Form parameters, plus the options to clear (`delete=`) when updating.
    pub fn params(&self) -> (Vec<(String, String)>, Vec<String>) {
        let mut p: Vec<(String, String)> = vec![
            ("schedule".into(), self.schedule.trim().to_string()),
            ("storage".into(), self.storage.clone()),
            ("mode".into(), self.mode.clone()),
            ("compress".into(), self.compress.clone()),
            ("enabled".into(), if self.enabled { "1" } else { "0" }.into()),
        ];
        let mut delete = Vec::new();
        if self.all {
            p.push(("all".into(), "1".into()));
            delete.push("vmid".to_string());
        } else {
            p.push(("vmid".into(), self.vmids.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",")));
            p.push(("all".into(), "0".into()));
        }
        let prune = self.retention.format();
        if prune.is_empty() {
            delete.push("prune-backups".into());
        } else {
            p.push(("prune-backups".into(), prune));
        }
        if self.comment.trim().is_empty() {
            delete.push("comment".into());
        } else {
            p.push(("comment".into(), self.comment.trim().to_string()));
        }
        (p, delete)
    }
}

/// HA resource (`/cluster/ha/resources` + `/cluster/ha/status/manager_status`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HaResource {
    /// "vm:100" / "ct:200"
    pub sid: String,
    /// requested state: started, stopped, ignored, disabled
    pub state: String,
    pub group: String,
    /// current state reported by the HA manager
    pub status: String,
    pub max_restart: u64,
    pub max_relocate: u64,
    /// PVE 9 only (true when not set)
    pub failback: bool,
    pub comment: String,
}

impl HaResource {
    pub fn spec(&self) -> crate::pve::cluster::HaResourceSpec {
        crate::pve::cluster::HaResourceSpec {
            state: self.state.clone(),
            group: self.group.clone(),
            max_restart: self.max_restart,
            max_relocate: self.max_relocate,
            failback: self.failback,
            comment: self.comment.clone(),
        }
    }
}

/// Last backup task of a guest (`/cluster/tasks`, type vzdump).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackupRun {
    pub vmid: u64,
    pub starttime: u64,
    pub running: bool,
    /// "OK", an error text, or "" while running
    pub status: String,
}

#[derive(Debug, Clone, Default)]
pub struct Extra {
    pub backups: Vec<Volume>,
    pub isos: Vec<Volume>,
    pub ct_templates: Vec<Volume>,
    pub jobs: Vec<BackupJob>,
    pub ha: Vec<HaResource>,
    pub ha_groups: Vec<String>,
    /// Full HA group definitions (PVE 8)
    pub ha_group_defs: Vec<crate::pve::cluster::HaGroup>,
    /// HA rules (PVE 9); `ha_rules_api` tells whether the cluster has them
    pub ha_rules: Vec<crate::pve::cluster::HaRule>,
    pub ha_rules_api: bool,
    /// Quorum, CRM master and per-node LRM state
    pub ha_status: Vec<crate::pve::cluster::HaStatusLine>,
    pub last_backup: Vec<BackupRun>,
    /// Next free VMID (`/cluster/nextid`)
    pub next_vmid: u64,
}

impl Extra {
    pub fn ha_for(&self, kind: &str, vmid: u64) -> Option<&HaResource> {
        let sid = format!("{}:{}", if kind == "lxc" { "ct" } else { "vm" }, vmid);
        self.ha.iter().find(|h| h.sid == sid)
    }
    pub fn backups_of(&self, vmid: u64) -> Vec<&Volume> {
        let mut v: Vec<&Volume> = self.backups.iter().filter(|b| b.vmid == vmid).collect();
        v.sort_by_key(|b| std::cmp::Reverse(b.ctime));
        v
    }
    pub fn last_backup_of(&self, vmid: u64) -> Option<&BackupRun> {
        self.last_backup.iter().filter(|r| r.vmid == vmid).max_by_key(|r| r.starttime)
    }

    /// Backup state of a guest for the tree shield. A job that covers several
    /// guests logs one task without guest id, so the newest archive of the guest
    /// counts too (what the Backups tab lists).
    pub fn backup_shield(&self, vmid: u64, now: u64) -> BackupShield {
        let task = self.last_backup_of(vmid);
        let archive = self.backups_of(vmid).into_iter().next();
        if let Some(t) = task.filter(|t| t.running) {
            return BackupShield::Running(t.starttime);
        }
        let archive_time = archive.map(|a| a.ctime).unwrap_or(0);
        if let Some(t) = task.filter(|t| t.status != "OK" && t.starttime >= archive_time) {
            return BackupShield::Failed(t.starttime, t.status.clone());
        }
        let task_ok = task.filter(|t| t.status == "OK").map(|t| t.starttime).unwrap_or(0);
        let (when, storage) = if archive_time >= task_ok {
            (archive_time, archive.map(|a| a.storage.clone()))
        } else {
            (task_ok, None)
        };
        if when == 0 {
            BackupShield::None
        } else if now.saturating_sub(when) <= STALE_BACKUP_SECS {
            BackupShield::Ok(when, storage)
        } else {
            BackupShield::Stale(when, storage)
        }
    }
}

/// A last backup older than this shows as stale (orange).
pub const STALE_BACKUP_SECS: u64 = 48 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupShield {
    Running(u64),
    /// Time of the newest backup, storage of its archive when known
    Ok(u64, Option<String>),
    Stale(u64, Option<String>),
    Failed(u64, String),
    None,
}

/// New guest settings (New VM dialog on a Proxmox cluster).
#[derive(Debug, Clone, Default)]
pub struct CreateSpec {
    /// true = LXC container, false = QEMU VM
    pub container: bool,
    pub node: String,
    pub vmid: u64,
    pub name: String,
    pub cores: u32,
    pub memory_mb: u64,
    /// Storage for the disk / root filesystem
    pub storage: String,
    pub disk_gb: u32,
    /// VM: ISO volid for the CD drive ("" = none). Container: template volid.
    pub media: String,
    pub bridge: String,
    /// VM: ostype (l26, win11, ...)
    pub ostype: String,
    /// Container root password (sent once, never stored)
    pub password: String,
    pub start: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_list_parse_and_order() {
        let v = serde_json::json!([
            {"text":"z.txt","filepath":"L3oudHh0","type":"f","leaf":true,"size":3},
            {"text":"etc","filepath":"L2V0Yw==","type":"d","leaf":false},
            {"text":"drive-scsi0.img.fidx","filepath":"L2RyaXZl","type":"v","leaf":0},
            {"text":"no-path","type":"f"}
        ]);
        let e = parse_file_list(&v);
        assert_eq!(e.len(), 3);
        assert!(e[0].is_dir() && e[1].is_dir());
        assert_eq!(e[2].name, "z.txt");
        assert!(!e[2].is_dir());
    }
}

#[cfg(test)]
mod shield_tests {
    use super::*;

    fn arch(vmid: u64, ctime: u64) -> Volume {
        Volume { vmid, ctime, storage: "PBS".into(), ..Default::default() }
    }
    fn run(vmid: u64, starttime: u64, status: &str, running: bool) -> BackupRun {
        BackupRun { vmid, starttime, status: status.into(), running }
    }

    #[test]
    fn shield_uses_archives_when_the_job_task_has_no_guest_id() {
        let now = 1_000_000;
        let mut x = Extra::default();
        assert_eq!(x.backup_shield(100, now), BackupShield::None);
        x.backups.push(arch(100, now - 3600));
        assert_eq!(x.backup_shield(100, now), BackupShield::Ok(now - 3600, Some("PBS".into())));
        x.backups = vec![arch(100, now - 5 * 86400)];
        assert!(matches!(x.backup_shield(100, now), BackupShield::Stale(..)));
        // a failed task newer than the last archive wins; an older one does not
        x.last_backup = vec![run(100, now - 60, "ERROR: boom", false)];
        assert!(matches!(x.backup_shield(100, now), BackupShield::Failed(..)));
        x.backups = vec![arch(100, now - 30)];
        assert!(matches!(x.backup_shield(100, now), BackupShield::Ok(..)));
        x.last_backup = vec![run(100, now - 10, "", true)];
        assert_eq!(x.backup_shield(100, now), BackupShield::Running(now - 10));
    }
}
