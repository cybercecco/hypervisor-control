//! Configuration shared between PCs through a file in a common folder
//! (Dropbox, OneDrive, Google Drive, a network share...).
//!
//! The file holds every saved pool / cluster profile and every Xen Orchestra profile,
//! credentials included. It is encrypted as a whole and can only be opened with the
//! master password:
//! - key: Argon2id(master password, random 16-byte salt), 64 MiB, 3 passes;
//! - cipher: AES-256-GCM, random 96-bit nonce at every write; the file header
//!   (format, version, KDF parameters, salt) is authenticated as associated data;
//! - the master password is never stored in the shared file. A PC can remember it
//!   ("remember on this PC"), encrypted with its local key like the other passwords.
//!
//! Changes made on several PCs are merged per profile (three-way merge): each PC keeps
//! a keyed fingerprint of every profile as it was at its last sync, so it knows which
//! side changed a profile, and deletions travel too. When both sides changed the same
//! profile, this PC's version wins and the conflict is reported.

use crate::config::{AppConfig, RemoteConnection, ServerConnectionConfig, SyncConfig, XoServerConfig};
use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FORMAT: &str = "inxpire-hypervisor-control-vault";
const VERSION: u32 = 1;
/// Suggested file name inside the shared folder
pub const FILE_NAME: &str = "inxpire-hypervisor-control.vault";
/// Shortest master password accepted
pub const MIN_PASSWORD: usize = 10;
/// Local-key id used to encrypt the remembered master password
const REMEMBER_ID: &str = "sync-master";

#[cfg(not(test))]
const M_COST: u32 = 64 * 1024; // KiB
#[cfg(test)]
const M_COST: u32 = 1024; // fast unit tests
const T_COST: u32 = 3;
const P_COST: u32 = 1;

/// On-disk shared file.
#[derive(Serialize, Deserialize, Debug, Clone)]
struct VaultFile {
    format: String,
    version: u32,
    kdf: String,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
    salt: String,
    nonce: String,
    data: String,
}

impl VaultFile {
    fn aad(&self) -> String {
        format!("{}|{}|{}|{}|{}|{}|{}", self.format, self.version, self.kdf, self.m_cost, self.t_cost, self.p_cost, self.salt)
    }
}

/// Decrypted content of the shared file.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct SharedProfiles {
    pub servers: Vec<ServerConnectionConfig>,
    pub xo_servers: Vec<XoServerConfig>,
    /// "Remote" tab connections (secrets inside the encrypted file)
    #[serde(default)]
    pub remotes: Vec<RemoteConnection>,
    #[serde(default)]
    pub remote_folders: Vec<String>,
    #[serde(default)]
    pub remote_creds: Vec<RemoteConnection>,
    /// Unix time of the write
    #[serde(default)]
    pub written_at: u64,
    /// Name of the PC that wrote it
    #[serde(default)]
    pub written_by: String,
}

/// Key derived from the master password, bound to one salt (one password).
#[derive(Clone)]
pub struct VaultKey {
    key: [u8; 32],
    salt: String,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
}

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultKey(..)")
    }
}

fn derive(password: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32], String> {
    let params = argon2::Params::new(m, t, p, Some(32)).map_err(|e| e.to_string())?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0u8; 32];
    a.hash_password_into(password.as_bytes(), salt, &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// New key with a fresh salt, for a new shared file or a new master password.
pub fn new_key(password: &str) -> Result<VaultKey, String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(format!("The master password must be at least {} characters long.", MIN_PASSWORD));
    }
    let salt: [u8; 16] = {
        let n = Aes256Gcm::generate_nonce(&mut OsRng); // 12 random bytes
        let m = Aes256Gcm::generate_nonce(&mut OsRng);
        let mut s = [0u8; 16];
        s[..12].copy_from_slice(&n);
        s[12..].copy_from_slice(&m[..4]);
        s
    };
    Ok(VaultKey {
        key: derive(password, &salt, M_COST, T_COST, P_COST)?,
        salt: B64.encode(salt),
        m_cost: M_COST,
        t_cost: T_COST,
        p_cost: P_COST,
    })
}

fn parse(text: &str, label: &str) -> Result<VaultFile, String> {
    let f: VaultFile = serde_json::from_str(text).map_err(|_| format!("{} is not a shared configuration file.", label))?;
    if f.format != FORMAT {
        return Err(format!("{} is not a shared configuration file.", label));
    }
    if f.version > VERSION {
        return Err("The shared file was written by a newer version of the app: update this PC first.".into());
    }
    if f.kdf != "argon2id" {
        return Err(format!("Unsupported key derivation '{}'.", f.kdf));
    }
    // Refuse absurd parameters from a tampered file (memory exhaustion).
    if f.m_cost > 1024 * 1024 || f.t_cost > 20 || f.p_cost > 16 {
        return Err("The shared file has invalid key parameters.".into());
    }
    Ok(f)
}

fn decrypt(f: &VaultFile, key: &[u8; 32]) -> Result<SharedProfiles, String> {
    let nonce = B64.decode(&f.nonce).map_err(|e| e.to_string())?;
    let data = B64.decode(&f.data).map_err(|e| e.to_string())?;
    if nonce.len() != 12 {
        return Err("The shared file is damaged.".into());
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: &data, aad: f.aad().as_bytes() })
        .map_err(|_| "Wrong master password, or the shared file is damaged.".to_string())?;
    serde_json::from_slice(&plain).map_err(|e| format!("The shared file is damaged: {}", e))
}

// ---------------------------------------------------------------- storage

/// Where the shared file lives.
pub enum Store {
    /// Folder synced by a desktop client, or network share
    File(PathBuf),
    /// Provider app folder, reached through its API
    Cloud(crate::cloud::CloudFile),
    /// WebDAV server
    WebDav(crate::cloud::WebDavFile),
}

const CLOUD_TOKEN_ID: &str = "sync-cloud";
/// `SyncConfig::provider` of a WebDAV target
pub const WEBDAV: &str = "webdav";

impl Store {
    pub fn for_config(sc: &SyncConfig) -> Result<Store, String> {
        if sc.provider.is_empty() {
            return Ok(Store::File(PathBuf::from(&sc.path)));
        }
        if sc.provider == WEBDAV {
            let password = if sc.cloud_token.is_empty() {
                String::new()
            } else {
                crate::config::vault::decrypt(CLOUD_TOKEN_ID, &sc.cloud_token)
                    .map_err(|e| format!("Cannot read the WebDAV password saved on this PC ({}): enter it again.", e))?
            };
            return Ok(Store::WebDav(crate::cloud::WebDavFile { url: sc.path.clone(), user: sc.cloud_account.clone(), password }));
        }
        let provider = crate::cloud::Provider::from_id(&sc.provider).ok_or_else(|| format!("Unknown provider '{}'.", sc.provider))?;
        if sc.cloud_token.is_empty() {
            return Err(format!("Sign in to {} again.", provider.name()));
        }
        let refresh_token = crate::config::vault::decrypt(CLOUD_TOKEN_ID, &sc.cloud_token)
            .map_err(|e| format!("Cannot read the {} sign-in saved on this PC ({}): sign in again.", provider.name(), e))?;
        Ok(Store::Cloud(crate::cloud::CloudFile { provider, refresh_token, name: if sc.path.is_empty() { FILE_NAME.into() } else { sc.path.clone() } }))
    }

    pub fn label(&self) -> String {
        match self {
            Store::File(p) => p.display().to_string(),
            Store::Cloud(c) => format!("{} ({})", c.provider.name(), c.name),
            Store::WebDav(w) => w.url.clone(),
        }
    }

    /// Text and version of the file, None if it does not exist.
    fn load(&self) -> Result<Option<(String, String)>, String> {
        match self {
            Store::File(p) => {
                if !p.exists() {
                    return Ok(None);
                }
                let text = std::fs::read_to_string(p).map_err(|e| format!("Cannot read {}: {}", p.display(), e))?;
                Ok(Some((text, file_version(p).unwrap_or_default())))
            }
            Store::WebDav(w) => Ok(match w.download()? {
                Some((bytes, v)) => Some((String::from_utf8(bytes).map_err(|_| format!("{} is damaged.", self.label()))?, v)),
                None => None,
            }),
            Store::Cloud(c) => Ok(match c.download()? {
                Some((bytes, v)) => Some((String::from_utf8(bytes).map_err(|_| format!("{} is damaged.", self.label()))?, v)),
                None => None,
            }),
        }
    }

    /// Write the file (atomically for files); returns the new version.
    fn save(&self, text: &str) -> Result<String, String> {
        match self {
            Store::File(path) => {
                if let Some(dir) = path.parent() {
                    if !dir.as_os_str().is_empty() && !dir.is_dir() {
                        return Err(format!("The folder {} does not exist.", dir.display()));
                    }
                }
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| FILE_NAME.into());
                let tmp = path.with_file_name(format!(".{}.tmp", name));
                std::fs::write(&tmp, text).map_err(|e| format!("Cannot write {}: {}", tmp.display(), e))?;
                std::fs::rename(&tmp, path).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("Cannot write {}: {}", path.display(), e)
                })?;
                Ok(file_version(path).unwrap_or_default())
            }
            Store::Cloud(c) => c.upload(text.as_bytes()),
            Store::WebDav(w) => w.upload(text.as_bytes()),
        }
    }

    /// Version of the file (changes at every write), None if it does not exist.
    pub fn version(&self) -> Result<Option<String>, String> {
        match self {
            Store::File(p) => Ok(if p.exists() { file_version(p) } else { None }),
            Store::Cloud(c) => c.version(),
            Store::WebDav(w) => w.version(),
        }
    }

    /// The refresh token, when the store is a provider (to persist rotations)
    fn refresh_token(&self) -> Option<&str> {
        match self {
            Store::Cloud(c) => Some(&c.refresh_token),
            Store::File(_) | Store::WebDav(_) => None,
        }
    }
}

fn file_version(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}.{}:{}", t.as_secs(), t.subsec_nanos(), m.len()))
}

/// Encrypt a provider refresh token with the local key, for `SyncConfig::cloud_token`.
pub fn seal_cloud_token(token: &str) -> Result<String, String> {
    crate::config::vault::encrypt(CLOUD_TOKEN_ID, token).map_err(|e| format!("Cannot keep the sign-in on this PC: {}", e))
}

/// Open the shared file with the master password.
pub fn unlock(store: &Store, password: &str) -> Result<(VaultKey, SharedProfiles), String> {
    let (text, _) = store.load()?.ok_or_else(|| format!("{} does not exist.", store.label()))?;
    let f = parse(&text, &store.label())?;
    let salt = B64.decode(&f.salt).map_err(|e| e.to_string())?;
    let key = VaultKey {
        key: derive(password, &salt, f.m_cost, f.t_cost, f.p_cost)?,
        salt: f.salt.clone(),
        m_cost: f.m_cost,
        t_cost: f.t_cost,
        p_cost: f.p_cost,
    };
    let data = decrypt(&f, &key.key)?;
    Ok((key, data))
}

/// Error when the master password was changed on another PC.
pub const PASSWORD_CHANGED: &str = "The master password was changed on another PC: enter the new one.";

/// Open the shared file with a key already derived in this session.
/// None when the file does not exist; also returns the file version.
pub fn open_with(store: &Store, key: &VaultKey) -> Result<Option<(SharedProfiles, String)>, String> {
    let Some((text, version)) = store.load()? else { return Ok(None) };
    let f = parse(&text, &store.label())?;
    if f.salt != key.salt {
        return Err(PASSWORD_CHANGED.into());
    }
    Ok(Some((decrypt(&f, &key.key)?, version)))
}

/// Encrypt and write the shared file; returns the new version.
pub fn write(store: &Store, key: &VaultKey, data: &SharedProfiles) -> Result<String, String> {
    let mut f = VaultFile {
        format: FORMAT.into(),
        version: VERSION,
        kdf: "argon2id".into(),
        m_cost: key.m_cost,
        t_cost: key.t_cost,
        p_cost: key.p_cost,
        salt: key.salt.clone(),
        nonce: String::new(),
        data: String::new(),
    };
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let plain = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key.key));
    let ct = cipher
        .encrypt(&nonce, Payload { msg: &plain, aad: f.aad().as_bytes() })
        .map_err(|_| "encryption failed".to_string())?;
    f.nonce = B64.encode(nonce);
    f.data = B64.encode(ct);
    let json = serde_json::to_string_pretty(&f).map_err(|e| e.to_string())?;
    store.save(&json)
}

// ---------------------------------------------------------------- merge

/// Keyed fingerprint of a profile: SHA-256(key || kind || json).
fn tag<T: Serialize>(key: &VaultKey, kind: &str, v: &T) -> String {
    let mut h = Sha256::new();
    h.update(key.key);
    h.update(kind.as_bytes());
    h.update(serde_json::to_vec(v).unwrap_or_default());
    B64.encode(h.finalize())
}

/// Profile as shared: per-PC fields removed.
fn shared_server(s: &ServerConnectionConfig) -> ServerConnectionConfig {
    let mut s = s.clone();
    s.last_connected = None;
    s
}

/// Three-way merge of one list. `base` holds the fingerprints of the last sync.
fn merge_list<T: Serialize + Clone>(
    kind: &str,
    local: &[T],
    remote: &[T],
    id: fn(&T) -> String,
    label: fn(&T) -> String,
    key: &VaultKey,
    base: &BTreeMap<String, String>,
    new_base: &mut BTreeMap<String, String>,
    conflicts: &mut Vec<String>,
) -> Vec<T> {
    let mut ids: Vec<String> = local.iter().map(id).collect();
    for r in remote {
        let i = id(r);
        if !ids.contains(&i) {
            ids.push(i);
        }
    }
    let mut out = Vec::new();
    for i in ids {
        let l = local.iter().find(|x| id(x) == i);
        let r = remote.iter().find(|x| id(x) == i);
        let tl = l.map(|x| tag(key, kind, x));
        let tr = r.map(|x| tag(key, kind, x));
        let b = base.get(&format!("{}:{}", kind, i));
        let chosen: Option<&T> = if tl == tr {
            l
        } else if b.is_some() && tl.as_ref() == b {
            r // changed (or deleted) only on the shared side
        } else if b.is_some() && tr.as_ref() == b {
            l // changed (or deleted) only here
        } else if b.is_none() && (l.is_none() || r.is_none()) {
            l.or(r) // new on one side
        } else {
            // Changed on both sides. Never lose an edit to a deletion; otherwise this PC wins.
            let name = l.or(r).map(label).unwrap_or_else(|| i.clone());
            conflicts.push(name);
            l.or(r)
        };
        if let Some(c) = chosen {
            new_base.insert(format!("{}:{}", kind, i), tag(key, kind, c));
            out.push(c.clone());
        }
    }
    out
}

/// Result of merging this PC's profiles with the shared file.
pub struct Merged {
    pub servers: Vec<ServerConnectionConfig>,
    pub xo_servers: Vec<XoServerConfig>,
    pub remotes: Vec<RemoteConnection>,
    pub remote_folders: Vec<String>,
    pub remote_creds: Vec<RemoteConnection>,
    pub base: BTreeMap<String, String>,
    pub conflicts: Vec<String>,
}

pub fn merge(cfg: &AppConfig, remote: &SharedProfiles, key: &VaultKey, base: &BTreeMap<String, String>) -> Merged {
    let local_srv: Vec<ServerConnectionConfig> = cfg.servers.iter().map(shared_server).collect();
    let remote_srv: Vec<ServerConnectionConfig> = remote.servers.iter().map(shared_server).collect();
    let mut new_base = BTreeMap::new();
    let mut conflicts = Vec::new();
    let mut servers = merge_list(
        "srv",
        &local_srv,
        &remote_srv,
        |s| s.id.clone(),
        |s| if s.name.is_empty() { s.host.clone() } else { s.name.clone() },
        key,
        base,
        &mut new_base,
        &mut conflicts,
    );
    // Keep this PC's "last connected" dates.
    for s in &mut servers {
        s.last_connected = cfg.servers.iter().find(|l| l.id == s.id).and_then(|l| l.last_connected.clone());
    }
    let xo_servers = merge_list(
        "xo",
        &cfg.xo_servers,
        &remote.xo_servers,
        |x| x.id.clone(),
        |x| format!("Xen Orchestra {}", if x.pool_name.is_empty() { &x.address } else { &x.pool_name }),
        key,
        base,
        &mut new_base,
        &mut conflicts,
    );
    let remotes = merge_list(
        "remote",
        &cfg.remotes,
        &remote.remotes,
        |r| r.id.clone(),
        |r| format!("Remote {}", r.title()),
        key,
        base,
        &mut new_base,
        &mut conflicts,
    );
    let remote_folders = merge_list(
        "rfolder",
        &cfg.remote_folders,
        &remote.remote_folders,
        |f| f.clone(),
        |f| format!("Remote folder {}", f),
        key,
        base,
        &mut new_base,
        &mut conflicts,
    );
    let remote_creds = merge_list(
        "rcred",
        &cfg.remote_creds,
        &remote.remote_creds,
        |r| r.id.clone(),
        |r| format!("{} login of folder {}", r.protocol.label(), r.folder),
        key,
        base,
        &mut new_base,
        &mut conflicts,
    );
    Merged { servers, xo_servers, remotes, remote_folders, remote_creds, base: new_base, conflicts }
}

fn host_name() -> String {
    for v in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(h) = std::env::var(v) {
            if !h.trim().is_empty() {
                return h.trim().to_string();
            }
        }
    }
    std::fs::read_to_string("/etc/hostname").map(|h| h.trim().to_string()).unwrap_or_default()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------- runtime

/// Sync state of this session.
#[derive(Default)]
pub struct SyncRuntime {
    /// Unlocked key (None = locked)
    pub key: Option<VaultKey>,
    /// Version of the shared file after our last read / write
    pub seen_version: Option<String>,
    pub last_check: Option<std::time::Instant>,
    /// Background check of the file version (network calls never block the UI)
    pending_check: Option<std::sync::mpsc::Receiver<Result<Option<String>, String>>>,
    pub error: Option<String>,
    pub conflicts: Vec<String>,
}

/// What a sync changed.
#[derive(Debug, Default, PartialEq)]
pub struct SyncReport {
    /// Profiles of this PC changed (received from the shared file)
    pub local_changed: bool,
    /// The shared file was rewritten
    pub shared_written: bool,
}

impl SyncRuntime {
    pub fn unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// Merge this PC's profiles with the shared file and write both where needed.
    /// A missing shared file is created from this PC's profiles.
    pub fn sync(&mut self, cfg: &mut AppConfig) -> Result<SyncReport, String> {
        let r = self.sync_inner(cfg);
        match &r {
            Ok(_) => self.error = None,
            Err(e) => {
                if e == PASSWORD_CHANGED {
                    self.key = None;
                    if let Some(s) = cfg.sync.as_mut() {
                        s.remembered.clear();
                    }
                    let _ = cfg.save();
                }
                self.error = Some(e.clone());
            }
        }
        r
    }

    fn sync_inner(&mut self, cfg: &mut AppConfig) -> Result<SyncReport, String> {
        let Some(sc) = cfg.sync.clone() else { return Err("Sharing is not set up on this PC.".into()) };
        let Some(key) = self.key.clone() else { return Err("The shared configuration is locked.".into()) };
        let store = Store::for_config(&sc)?;
        let result = (|| -> Result<SyncReport, String> {
            let (remote, mut version) = match open_with(&store, &key)? {
                Some((r, v)) => (r, Some(v)),
                None => (SharedProfiles::default(), None),
            };
            let m = merge(cfg, &remote, &key, &sc.base);
            self.conflicts = m.conflicts.clone();

            let mut report = SyncReport::default();
            let norm = |p: &SharedProfiles| SharedProfiles {
                servers: p.servers.iter().map(shared_server).collect(),
                xo_servers: p.xo_servers.clone(),
                remotes: p.remotes.clone(),
                remote_folders: p.remote_folders.clone(),
                remote_creds: p.remote_creds.clone(),
                written_at: 0,
                written_by: String::new(),
            };
            let shared_now = SharedProfiles { servers: m.servers.iter().map(shared_server).collect(), xo_servers: m.xo_servers.clone(), remotes: m.remotes.clone(), remote_folders: m.remote_folders.clone(), remote_creds: m.remote_creds.clone(), written_at: 0, written_by: String::new() };
            if version.is_none() || shared_now != norm(&remote) {
                let mut out = shared_now;
                out.written_at = now_secs();
                out.written_by = host_name();
                version = Some(write(&store, &key, &out)?);
                report.shared_written = true;
            }

            if m.servers != cfg.servers || m.xo_servers != cfg.xo_servers || m.remotes != cfg.remotes || m.remote_folders != cfg.remote_folders || m.remote_creds != cfg.remote_creds {
                report.local_changed = true;
                cfg.servers = m.servers;
                cfg.xo_servers = m.xo_servers;
                cfg.remotes = m.remotes;
                cfg.remote_folders = m.remote_folders;
                cfg.remote_creds = m.remote_creds;
                if let Some(a) = cfg.active_server_id.clone() {
                    if !cfg.servers.iter().any(|s| s.id == a) {
                        cfg.active_server_id = cfg.servers.first().map(|s| s.id.clone());
                    }
                }
            }
            if let Some(s) = cfg.sync.as_mut() {
                s.base = m.base;
                s.last_sync = Some(local_time_string());
            }
            self.seen_version = version;
            Ok(report)
        })();
        persist_rotated_token(cfg, &store);
        let report = result?;
        cfg.save()?;
        Ok(report)
    }

    /// True when another PC rewrote the shared file since our last read or write.
    /// The version is fetched in a background thread at most every `every`;
    /// call this at every frame.
    pub fn changed_elsewhere(&mut self, cfg: &AppConfig, every: std::time::Duration) -> bool {
        let Some(sc) = &cfg.sync else { return false };
        if self.key.is_none() {
            self.pending_check = None;
            return false;
        }
        if let Some(rx) = &self.pending_check {
            return match rx.try_recv() {
                Ok(Ok(v)) => {
                    self.pending_check = None;
                    v.is_some() && v != self.seen_version
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending_check = None;
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => false,
            };
        }
        if self.last_check.map(|t| t.elapsed() < every).unwrap_or(false) {
            return false;
        }
        self.last_check = Some(std::time::Instant::now());
        let store = match Store::for_config(sc) {
            Ok(s) => s,
            Err(_) => return false,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(store.version());
        });
        self.pending_check = Some(rx);
        false
    }
}

/// Save a refresh token the provider replaced during the last calls.
fn persist_rotated_token(cfg: &mut AppConfig, store: &Store) {
    let Some(old) = store.refresh_token() else { return };
    if let Some(new) = crate::cloud::take_rotated(old) {
        if let (Some(s), Ok(sealed)) = (cfg.sync.as_mut(), seal_cloud_token(&new)) {
            s.cloud_token = sealed;
        }
    }
}

fn local_time_string() -> String {
    // Unix time is enough for ordering; shown as a date by the dialog when possible.
    let secs = now_secs();
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (UTC), Howard Hinnant's algorithm.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, m, d, rem / 3600, (rem % 3600) / 60)
}

// ---------------------------------------------------------------- set-up helpers

/// Target in a folder or network share (a folder gets the default file name).
pub fn folder_target(path: &str) -> SyncConfig {
    SyncConfig { path: path.trim().to_string(), ..Default::default() }
}

/// Target in a provider's app folder, after sign-in.
pub fn cloud_target(s: &crate::cloud::SignIn) -> Result<SyncConfig, String> {
    Ok(SyncConfig {
        path: FILE_NAME.into(),
        provider: s.provider.id().into(),
        cloud_token: seal_cloud_token(&s.refresh_token)?,
        cloud_account: s.account.clone(),
        ..Default::default()
    })
}

/// Target on a WebDAV server; checks the folder and the credentials.
pub fn webdav_target(url: &str, user: &str, password: &str) -> Result<SyncConfig, String> {
    let url = crate::cloud::webdav_file_url(url, FILE_NAME)?;
    if user.trim().is_empty() {
        return Err("Enter the WebDAV user name.".into());
    }
    crate::cloud::WebDavFile { url: url.clone(), user: user.trim().into(), password: password.into() }.check_folder()?;
    Ok(SyncConfig {
        path: url,
        provider: WEBDAV.into(),
        cloud_token: seal_cloud_token(password)?,
        cloud_account: user.trim().into(),
        ..Default::default()
    })
}

/// The shared file of a target already exists.
pub fn target_exists(target: &SyncConfig) -> Result<bool, String> {
    Ok(Store::for_config(target)?.version()?.is_some())
}

fn same_target(a: &SyncConfig, b: &SyncConfig) -> bool {
    a.provider == b.provider && a.path == b.path && (a.provider.is_empty() || a.cloud_account == b.cloud_account)
}

/// Create a new shared file from this PC's profiles and link this PC to it.
pub fn create(cfg: &mut AppConfig, rt: &mut SyncRuntime, target: SyncConfig, password: &str, remember: bool) -> Result<SyncReport, String> {
    if target.path.is_empty() {
        return Err("Choose where to save the shared file.".into());
    }
    if target_exists(&target)? {
        return Err("A shared file already exists there: use \"Join\" to open it.".into());
    }
    let key = new_key(password)?;
    link(cfg, rt, target, key, password, remember)
}

/// Link this PC to an existing shared file and merge its profiles.
pub fn join(cfg: &mut AppConfig, rt: &mut SyncRuntime, target: SyncConfig, password: &str, remember: bool) -> Result<SyncReport, String> {
    let (key, _) = unlock(&Store::for_config(&target)?, password)?;
    link(cfg, rt, target, key, password, remember)
}

fn link(cfg: &mut AppConfig, rt: &mut SyncRuntime, mut target: SyncConfig, key: VaultKey, password: &str, remember: bool) -> Result<SyncReport, String> {
    let previous = cfg.sync.clone();
    // A new link has no merge base: profiles on both sides are kept, this PC wins on differences.
    target.base = match &previous {
        Some(s) if same_target(s, &target) => s.base.clone(),
        _ => BTreeMap::new(),
    };
    target.remembered = if remember { remember_password(password)? } else { String::new() };
    target.last_sync = None;
    cfg.sync = Some(target);
    rt.key = Some(key);
    rt.seen_version = None;
    let r = rt.sync(cfg);
    if r.is_err() {
        cfg.sync = previous;
        rt.key = None;
    }
    r
}

/// Unlock an already linked shared file.
pub fn unlock_linked(cfg: &mut AppConfig, rt: &mut SyncRuntime, password: &str, remember: bool) -> Result<SyncReport, String> {
    let Some(sc) = cfg.sync.clone() else { return Err("Sharing is not set up on this PC.".into()) };
    let store = Store::for_config(&sc)?;
    let key = if store.version()?.is_some() {
        unlock(&store, password)?.0
    } else {
        // The file disappeared (moved or deleted): recreate it with this password.
        new_key(password)?
    };
    rt.key = Some(key);
    if let Some(s) = cfg.sync.as_mut() {
        s.remembered = if remember { remember_password(password)? } else { String::new() };
    }
    rt.sync(cfg)
}

/// Unlock with the password remembered on this PC, if any.
pub fn unlock_remembered(cfg: &mut AppConfig, rt: &mut SyncRuntime) -> Option<Result<SyncReport, String>> {
    let sc = cfg.sync.clone()?;
    if sc.remembered.is_empty() {
        return None;
    }
    let pw = match crate::config::vault::decrypt(REMEMBER_ID, &sc.remembered) {
        Ok(p) => p,
        Err(e) => return Some(Err(format!("Cannot read the remembered master password: {}", e))),
    };
    let r = unlock_linked(cfg, rt, &pw, true);
    if let Err(e) = &r {
        if e.starts_with("Wrong master password") {
            if let Some(s) = cfg.sync.as_mut() {
                s.remembered.clear();
            }
            let _ = cfg.save();
        }
    }
    Some(r)
}

/// Change the master password: rewrite the shared file with a new key.
pub fn change_password(cfg: &mut AppConfig, rt: &mut SyncRuntime, new_password: &str) -> Result<(), String> {
    if rt.key.is_none() {
        return Err("Unlock the shared configuration first.".into());
    }
    let key = new_key(new_password)?;
    rt.sync(cfg)?;
    let sc = cfg.sync.clone().ok_or("Sharing is not set up on this PC.")?;
    let store = Store::for_config(&sc)?;
    let (mut data, _) = open_with(&store, rt.key.as_ref().unwrap())?.ok_or("The shared file disappeared.")?;
    data.written_at = now_secs();
    data.written_by = host_name();
    let version = write(&store, &key, &data)?;
    // Fingerprints are keyed: recompute them with the new key.
    let base = merge(cfg, &data, &key, &BTreeMap::new()).base;
    if let Some(s) = cfg.sync.as_mut() {
        s.base = base;
        if !s.remembered.is_empty() {
            s.remembered = remember_password(new_password)?;
        }
    }
    rt.key = Some(key);
    rt.seen_version = Some(version);
    persist_rotated_token(cfg, &store);
    cfg.save()?;
    Ok(())
}

/// Stop sharing on this PC (the shared file and the local profiles stay as they are).
pub fn unlink(cfg: &mut AppConfig, rt: &mut SyncRuntime) {
    cfg.sync = None;
    *rt = SyncRuntime::default();
    let _ = cfg.save();
}

pub fn forget_password(cfg: &mut AppConfig) {
    if let Some(s) = cfg.sync.as_mut() {
        s.remembered.clear();
    }
    let _ = cfg.save();
}


fn remember_password(pw: &str) -> Result<String, String> {
    crate::config::vault::encrypt(REMEMBER_ID, pw).map_err(|e| format!("Cannot remember the password on this PC: {}", e))
}

/// Cloud-synced folders found on this PC, as (label, folder).
pub fn cloud_folders() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mut push = |label: &str, p: PathBuf| {
        if p.is_dir() && !out.iter().any(|(_, q)| q == &p) {
            out.push((label.to_string(), p));
        }
    };
    for (var, label) in [("OneDrive", "OneDrive"), ("OneDriveCommercial", "OneDrive (work)"), ("OneDriveConsumer", "OneDrive")] {
        if let Some(p) = std::env::var_os(var) {
            push(label, PathBuf::from(p));
        }
    }
    if let Some(h) = &home {
        push("Dropbox", h.join("Dropbox"));
        push("OneDrive", h.join("OneDrive"));
        push("Google Drive", h.join("Google Drive"));
        push("Google Drive", h.join("GoogleDrive"));
        push("Google Drive", h.join("My Drive"));
        if let Ok(rd) = std::fs::read_dir(h) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("OneDrive - ") || n.starts_with("Dropbox (") {
                    push(&n, e.path());
                }
            }
        }
        // macOS File Provider folders: ~/Library/CloudStorage/{Dropbox, OneDrive-x, GoogleDrive-x}
        if let Ok(rd) = std::fs::read_dir(h.join("Library").join("CloudStorage")) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                let p = e.path();
                if n.starts_with("GoogleDrive") {
                    for sub in ["My Drive", "Il mio Drive"] {
                        push("Google Drive", p.join(sub));
                    }
                } else if n.starts_with("OneDrive") {
                    push("OneDrive", p);
                } else if n.starts_with("Dropbox") {
                    push("Dropbox", p);
                }
            }
        }
    }
    // Google Drive for desktop on Windows mounts a drive letter (G: by default).
    #[cfg(windows)]
    for letter in ['G', 'H', 'I'] {
        for sub in ["My Drive", "Il mio Drive"] {
            push("Google Drive", PathBuf::from(format!("{}:\\{}", letter, sub)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srv(id: &str, pw: &str) -> ServerConnectionConfig {
        ServerConnectionConfig { id: id.into(), name: id.into(), host: format!("{}.lan", id), password: pw.into(), ..Default::default() }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ihc-sync-{}-{}", name, std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d.join(FILE_NAME)
    }

    #[test]
    fn test_write_and_unlock_roundtrip() {
        let p = tmp("roundtrip");
        let key = new_key("correct horse battery").unwrap();
        let data = SharedProfiles { servers: vec![srv("a", "s3cret-pw")], ..Default::default() };
        let st = Store::File(p.clone());
        write(&st, &key, &data).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("s3cret-pw"), "credentials must be encrypted");
        assert!(!text.contains("a.lan"), "hosts must be encrypted too");
        let (_, back) = unlock(&st, "correct horse battery").unwrap();
        assert_eq!(back.servers[0].password, "s3cret-pw");
        assert!(unlock(&st, "wrong password!!").unwrap_err().starts_with("Wrong master password"));
        // Header tampering (e.g. weaker parameters) breaks authentication.
        let tampered = text.replace("\"t_cost\": 3", "\"t_cost\": 1");
        std::fs::write(&p, tampered).unwrap();
        assert!(unlock(&st, "correct horse battery").is_err());
        assert!(new_key("short").is_err());
    }

    #[test]
    fn test_three_way_merge() {
        let key = new_key("correct horse battery").unwrap();
        let mut base_cfg = AppConfig::default();
        base_cfg.servers = vec![srv("a", "1"), srv("b", "1"), srv("c", "1"), srv("d", "1")];
        let base = merge(&base_cfg, &SharedProfiles { servers: base_cfg.servers.clone(), ..Default::default() }, &key, &BTreeMap::new()).base;

        // Here: a edited, c deleted, e added. Shared: b edited, d deleted, f added.
        let mut local = base_cfg.clone();
        local.servers = vec![srv("a", "2"), srv("b", "1"), srv("d", "1"), srv("e", "1")];
        local.servers[0].last_connected = Some("yesterday".into());
        let remote = SharedProfiles { servers: vec![srv("a", "1"), srv("b", "2"), srv("c", "1"), srv("f", "1")], ..Default::default() };
        let m = merge(&local, &remote, &key, &base);
        let got: Vec<(String, String)> = m.servers.iter().map(|s| (s.id.clone(), s.password.clone())).collect();
        assert_eq!(
            got,
            vec![("a".into(), "2".into()), ("b".into(), "2".into()), ("e".into(), "1".into()), ("f".into(), "1".into())]
        );
        assert_eq!(m.servers[0].last_connected.as_deref(), Some("yesterday"), "per-PC field kept");
        assert!(m.conflicts.is_empty());

        // Both sides edit the same profile: this PC wins, conflict reported.
        let mut l2 = base_cfg.clone();
        l2.servers[0].password = "here".into();
        let r2 = SharedProfiles { servers: vec![srv("a", "there"), srv("b", "1"), srv("c", "1"), srv("d", "1")], ..Default::default() };
        let m2 = merge(&l2, &r2, &key, &base);
        assert_eq!(m2.servers[0].password, "here");
        assert_eq!(m2.conflicts, vec!["a".to_string()]);
    }

    #[test]
    fn test_sync_between_two_pcs() {
        let _guard = crate::config::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = tmp("twopcs");
        let _ = std::fs::remove_file(&p);
        let path = p.to_string_lossy().to_string();
        // Configs are only saved through a temporary file in this test.
        let cfg_file = p.with_file_name("connections.json");
        *crate::config::TEST_CONFIG_FILE.lock().unwrap() = Some(cfg_file.clone());

        let mut pc1 = AppConfig::default();
        pc1.servers = vec![srv("a", "pw-a")];
        let mut rt1 = SyncRuntime::default();
        create(&mut pc1, &mut rt1, folder_target(&path), "correct horse battery", false).unwrap();
        assert!(create(&mut AppConfig::default(), &mut SyncRuntime::default(), folder_target(&path), "correct horse battery", false).is_err());

        let mut pc2 = AppConfig::default();
        pc2.servers = vec![srv("b", "pw-b")];
        let mut rt2 = SyncRuntime::default();
        assert!(join(&mut pc2, &mut rt2, folder_target(&path), "wrong password!!", false).is_err());
        assert!(pc2.sync.is_none());
        let r = join(&mut pc2, &mut rt2, folder_target(&path), "correct horse battery", true).unwrap();
        assert!(r.local_changed && r.shared_written);
        assert_eq!(pc2.servers.len(), 2);
        assert!(!pc2.sync.as_ref().unwrap().remembered.is_empty());

        // PC1 picks up PC2's profile, then deletes it; PC2 receives the deletion.
        rt1.sync(&mut pc1).unwrap();
        assert_eq!(pc1.servers.len(), 2);
        pc1.servers.retain(|s| s.id != "b");
        rt1.sync(&mut pc1).unwrap();
        rt2.sync(&mut pc2).unwrap();
        assert_eq!(pc2.servers.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["a"]);

        // Password change on PC1: PC2 must unlock again with the new one.
        change_password(&mut pc1, &mut rt1, "a brand new master pw").unwrap();
        assert_eq!(rt2.sync(&mut pc2).unwrap_err(), PASSWORD_CHANGED);
        assert!(!rt2.unlocked());
        assert!(pc2.sync.as_ref().unwrap().remembered.is_empty());
        unlock_linked(&mut pc2, &mut rt2, "a brand new master pw", false).unwrap();
        assert!(rt2.unlocked());

        *crate::config::TEST_CONFIG_FILE.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
