use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Single saved pool or server connection configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerConnectionConfig {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub verify_tls: bool,
    pub accept_self_signed: bool,
    pub auto_connect: bool,
    pub last_connected: Option<String>,
    /// "" = XCP-ng / XenServer, "proxmox" = Proxmox VE
    #[serde(default)]
    pub kind: String,
}

impl ServerConnectionConfig {
    pub fn is_proxmox(&self) -> bool {
        self.kind == "proxmox"
    }
}

impl Default for ServerConnectionConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            host: String::new(),
            port: 443,
            username: "root".into(),
            password: "".into(),
            verify_tls: true,
            accept_self_signed: true,
            auto_connect: false,
            last_connected: None,
            kind: String::new(),
        }
    }
}

/// Global application configuration managing saved servers and connection credentials.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub servers: Vec<ServerConnectionConfig>,
    pub active_server_id: Option<String>,
    pub auto_connect_on_startup: bool,
    /// Xen Orchestra servers (backup status / restore). Absent in older files.
    #[serde(default)]
    pub xo_servers: Vec<XoServerConfig>,
    /// Look for a new version at every start and install it where possible
    #[serde(default = "default_true")]
    pub check_updates: bool,
    /// Shared configuration file (cloud / network folder), see `sync.rs`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncConfig>,
    /// Remote Desktop logins remembered per VM (console "Switch to Remote
    /// Desktop"). Kept on this PC only, password encrypted like the others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rdp_logins: Vec<RdpLogin>,
    /// "Remote" tab: machines reached directly by RDP, VNC or SSH. Shared like
    /// the pools; secrets encrypted on disk.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remotes: Vec<RemoteConnection>,
    /// Remote tree folders created by hand ("Customer/Site/Rack"), kept even
    /// when empty. Shared with the connections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_folders: Vec<String>,
    /// Logins set on a Remote folder, inherited by the connections under it
    /// that have none of their own. One entry per folder and protocol:
    /// `folder` = full tree path ("Customer/Site"), `protocol`, the login
    /// fields; `id` = "cred:<path>|<protocol>". Encrypted and shared like the
    /// connections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_creds: Vec<RemoteConnection>,
    /// View > Dark theme (this PC only)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dark_theme: bool,
    /// Palette of the theme, one of `ui::theme::PALETTES`; empty = the first (this PC only)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub palette: String,
    /// Translucent panels over the globe, on unless turned off (this PC only)
    #[serde(default = "default_true")]
    pub glass: bool,
    /// How much of the globe shows through the panels of Glass, 0 to 100 (this PC only)
    #[serde(default = "default_transparency")]
    pub glass_transparency: u8,
    /// Size of the text, and of the interface with it, in percent (this PC only)
    #[serde(default = "default_text_size")]
    pub text_size: u8,
    /// Keyboard layout of the guests, to paste on the console; empty = from the language (this PC only)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guest_keyboard: String,
    /// Task lists: leave out the running tasks still at 0% (this PC only)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_idle_tasks: bool,
    /// MCP server for AI clients (this PC only)
    #[serde(default)]
    pub mcp: McpConfig,
}

/// MCP server settings (Tools > AI assistant).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct McpConfig {
    #[serde(default)]
    pub enabled: bool,
    /// 0 = default port
    #[serde(default)]
    pub port: u16,
    /// Access token, encrypted with the app vault
    #[serde(default)]
    pub token: String,
}

impl McpConfig {
    pub fn port(&self) -> u16 {
        if self.port == 0 { crate::mcp::DEFAULT_PORT } else { self.port }
    }
}

/// Protocol of a Remote connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteProtocol {
    #[default]
    Rdp,
    Vnc,
    Ssh,
}

impl RemoteProtocol {
    pub const ALL: [RemoteProtocol; 3] = [RemoteProtocol::Rdp, RemoteProtocol::Vnc, RemoteProtocol::Ssh];
    pub fn label(self) -> &'static str {
        match self {
            RemoteProtocol::Rdp => "RDP",
            RemoteProtocol::Vnc => "VNC",
            RemoteProtocol::Ssh => "SSH",
        }
    }
    pub fn default_port(self) -> u16 {
        match self {
            RemoteProtocol::Rdp => 3389,
            RemoteProtocol::Vnc => 5900,
            RemoteProtocol::Ssh => 22,
        }
    }
}

/// A machine of the "Remote" tab. The tree is customer / folder path / name.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteConnection {
    pub id: String,
    pub name: String,
    pub host: String,
    /// 0 = protocol default
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub protocol: RemoteProtocol,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// RDP domain
    #[serde(default)]
    pub domain: String,
    /// SSH private key (OpenSSH / PEM text)
    #[serde(default)]
    pub private_key: String,
    #[serde(default)]
    pub key_passphrase: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub customer: String,
    /// Sub-folders under the customer, "Site/Servers"
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Hypervisor VM this machine is (General tab "Add to Remote"); its Remote
    /// Desktop login is shared with the VM console.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vm_uuid: String,
}

impl RemoteConnection {
    /// No login of its own for its protocol (VNC: no password): it inherits
    /// the one of the nearest folder that has one.
    pub fn has_no_login(&self) -> bool {
        match self.protocol {
            RemoteProtocol::Vnc => self.password.is_empty(),
            _ => self.username.is_empty() && self.password.is_empty() && self.private_key.is_empty(),
        }
    }

    /// Id of the folder login entry of `path` for `protocol`.
    pub fn cred_id(path: &str, protocol: RemoteProtocol) -> String {
        format!("cred:{}|{}", path, protocol.label())
    }

    /// The connection with the login it will use: its own, or the one of the
    /// nearest folder above it (and that folder's path).
    pub fn with_inherited(&self, creds: &[RemoteConnection]) -> (RemoteConnection, Option<String>) {
        let mut c = self.clone();
        if !self.has_no_login() {
            return (c, None);
        }
        let path = self.path();
        for n in (1..=path.len()).rev() {
            let p = path[..n].join("/");
            if let Some(f) = creds.iter().find(|f| f.folder == p && f.protocol == self.protocol) {
                c.username = f.username.clone();
                c.password = f.password.clone();
                c.domain = f.domain.clone();
                c.private_key = f.private_key.clone();
                c.key_passphrase = f.key_passphrase.clone();
                return (c, Some(path[..n].join(" / ")));
            }
        }
        (c, None)
    }

    pub fn port(&self) -> u16 {
        if self.port == 0 { self.protocol.default_port() } else { self.port }
    }
    pub fn title(&self) -> &str {
        if self.name.trim().is_empty() { &self.host } else { &self.name }
    }
    /// "Customer / folder / name", as shown in the VM General tab.
    pub fn path_label(&self) -> String {
        let mut p = self.path();
        p.push(self.title().to_string());
        p.join(" / ")
    }

    /// Tree path: customer, then the folder parts (empty parts dropped).
    pub fn path(&self) -> Vec<String> {
        let mut p: Vec<String> = Vec::new();
        let c = self.customer.trim();
        p.push(if c.is_empty() { "(no customer)".to_string() } else { c.to_string() });
        p.extend(self.folder.split('/').map(str::trim).filter(|s| !s.is_empty()).map(String::from));
        p
    }
    fn secrets_mut(&mut self) -> [(&'static str, &mut String); 3] {
        [("password", &mut self.password), ("private key", &mut self.private_key), ("key passphrase", &mut self.key_passphrase)]
    }
    fn vault_id(&self) -> String {
        format!("remote:{}", self.id)
    }
}

impl std::fmt::Debug for RemoteConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Secrets never printed
        f.debug_struct("RemoteConnection")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("protocol", &self.protocol)
            .field("username", &self.username)
            .field("customer", &self.customer)
            .field("folder", &self.folder)
            .finish()
    }
}

/// Remote Desktop login of each VM (by VM key), the same in the VM console and in Remote: the
/// one of the Remote connection linked to the VM (its own, or inherited from its folder), else
/// the one remembered by the console.
pub fn shared_rdp_logins(saved: &[RdpLogin], remotes: &[RemoteConnection], creds: &[RemoteConnection]) -> std::collections::HashMap<String, RdpLogin> {
    let mut m: std::collections::HashMap<String, RdpLogin> = saved.iter().map(|l| (l.vm_uuid.clone(), l.clone())).collect();
    for r in remotes.iter().filter(|r| !r.vm_uuid.is_empty() && r.protocol == RemoteProtocol::Rdp) {
        let c = r.with_inherited(creds).0;
        if !c.username.is_empty() {
            m.insert(c.vm_uuid.clone(), RdpLogin { vm_uuid: c.vm_uuid, username: c.username, domain: c.domain, password: c.password });
        }
    }
    m
}

/// A Remote Desktop login for one VM (by uuid).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RdpLogin {
    pub vm_uuid: String,
    pub username: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub password: String,
}

impl RdpLogin {
    /// Key of the password in the vault.
    pub fn vault_id(&self) -> String {
        format!("rdp:{}", self.vm_uuid)
    }
}

impl std::fmt::Debug for RdpLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the password (events, logs, panics).
        f.debug_struct("RdpLogin").field("vm_uuid", &self.vm_uuid).field("username", &self.username).field("domain", &self.domain).finish()
    }
}

/// Link of this PC to a shared, master-password protected configuration file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SyncConfig {
    /// Full path of the shared file (Dropbox, OneDrive, Google Drive or network folder)
    pub path: String,
    /// Master password kept on this PC ("remember"), encrypted with the local key
    /// like the other saved passwords. Empty = ask at every start.
    #[serde(default)]
    pub remembered: String,
    /// Keyed fingerprints of every profile at the last sync (three-way merge base).
    /// They reveal nothing without the master password.
    #[serde(default)]
    pub base: std::collections::BTreeMap<String, String>,
    /// Date of the last successful sync, for display
    #[serde(default)]
    pub last_sync: Option<String>,
    /// "" = file in a folder / network share (`path`); "dropbox", "gdrive", "onedrive" =
    /// file in the provider's app folder (`path` is then the file name)
    #[serde(default)]
    pub provider: String,
    /// OAuth refresh token of the provider, encrypted with the local key
    #[serde(default)]
    pub cloud_token: String,
    /// Signed-in account, for display
    #[serde(default)]
    pub cloud_account: String,
}

fn default_text_size() -> u8 {
    100
}

fn default_transparency() -> u8 {
    crate::ui::theme::TRANSPARENCY
}

fn default_true() -> bool {
    true
}

/// A Xen Orchestra server. The password is stored encrypted like pool passwords.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct XoServerConfig {
    pub id: String,
    /// UUID of the pool (or standalone host's pool) this XO backs up. Empty in
    /// files written by 0.4.x: such an entry is offered to the first pool opened.
    #[serde(default)]
    pub pool_uuid: String,
    /// Pool name, for display only
    #[serde(default)]
    pub pool_name: String,
    /// "password" (optionally with a 2FA code at each connection) or "token"
    #[serde(default)]
    pub auth_mode: String,
    /// XO authentication token (encrypted on disk like the password)
    #[serde(default)]
    pub token: String,
    /// "host" or "host:port"
    pub address: String,
    pub username: String,
    pub password: String,
    pub accept_self_signed: bool,
    pub auto_connect: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        // New installation: no saved pools, nothing to connect to.
        Self {
            servers: Vec::new(),
            active_server_id: None,
            auto_connect_on_startup: true,
            xo_servers: Vec::new(),
            check_updates: true,
            sync: None,
            rdp_logins: Vec::new(),
            remotes: Vec::new(),
            remote_folders: Vec::new(),
            remote_creds: Vec::new(),
            dark_theme: false,
            palette: String::new(),
            hide_idle_tasks: false,
            guest_keyboard: String::new(),
            glass: true,
            glass_transparency: default_transparency(),
            text_size: default_text_size(),
            mcp: McpConfig::default(),
        }
    }
}

impl AppConfig {
    /// Per-user configuration directory (created with owner-only permissions).
    /// - Windows: %APPDATA%\\inxpire_xcp_control
    /// - macOS:   ~/Library/Application Support/inxpire_xcp_control
    /// - Linux:   $XDG_CONFIG_HOME/inxpire_xcp_control or ~/.config/inxpire_xcp_control
    ///
    /// Tests get a temporary directory of their own: they can never reach the real one.
    #[cfg(test)]
    pub fn config_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("inxpire_test_config_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// Per-user configuration directory, see above.
    #[cfg(not(test))]
    pub fn config_dir() -> PathBuf {
        let base: Option<PathBuf> = {
            #[cfg(target_os = "windows")]
            { std::env::var_os("APPDATA").map(PathBuf::from) }
            #[cfg(target_os = "macos")]
            { std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support")) }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                std::env::var_os("XDG_CONFIG_HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            }
        };
        let dir = base.unwrap_or_else(|| PathBuf::from(".")).join("inxpire_xcp_control");
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        dir
    }

    /// Resolve the path where `connections.json` should be stored.
    ///
    /// Security: the file contains credentials, so it is never read from or written to
    /// the current working directory implicitly (a planted `connections.json` there could
    /// redirect auto-connect, with saved root passwords, to an attacker host).
    /// Portable mode is opt-in via the `INXPIRE_XCP_CONFIG` environment variable.
    #[cfg(test)]
    pub fn config_file_path() -> PathBuf {
        TEST_CONFIG_FILE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| Self::config_dir().join("connections.json"))
    }

    /// Path of `connections.json`, see above.
    #[cfg(not(test))]
    pub fn config_file_path() -> PathBuf {
        if let Some(p) = std::env::var_os("INXPIRE_XCP_CONFIG").filter(|v| !v.is_empty()) {
            return PathBuf::from(p);
        }
        Self::config_dir().join("connections.json")
    }

    /// Load the persistent connection configuration from disk.
    pub fn load() -> Self {
        let path = Self::config_file_path();
        let read = read_config(&path);
        if let Ok(Some(mut config)) = read {
            {
                // Tighten permissions on files written by older versions.
                let _ = restrict_permissions(&path);

                let mut legacy_plaintext = false;
                for srv in &mut config.servers {
                    if srv.password.is_empty() {
                        continue;
                    }
                    if vault::is_encrypted(&srv.password) {
                        match vault::decrypt(&srv.id, &srv.password) {
                            Ok(pw) => srv.password = pw,
                            Err(e) => {
                                eprintln!("WARNING: cannot decrypt saved password for '{}': {}", srv.id, e);
                                srv.password.clear();
                            }
                        }
                    } else {
                        // Plaintext password written by an older version: re-save encrypted.
                        legacy_plaintext = true;
                    }
                }
                for xo in &mut config.xo_servers {
                    let id = xo.id.clone();
                    for field in [&mut xo.password, &mut xo.token] {
                        if field.is_empty() {
                            continue;
                        }
                        if vault::is_encrypted(field) {
                            match vault::decrypt(&id, field) {
                                Ok(pw) => *field = pw,
                                Err(e) => {
                                    eprintln!("WARNING: cannot decrypt saved XO credential for '{}': {}", id, e);
                                    field.clear();
                                }
                            }
                        } else {
                            legacy_plaintext = true;
                        }
                    }
                }
                for login in &mut config.rdp_logins {
                    if login.password.is_empty() {
                        continue;
                    }
                    if vault::is_encrypted(&login.password) {
                        match vault::decrypt(&login.vault_id(), &login.password) {
                            Ok(pw) => login.password = pw,
                            Err(e) => {
                                eprintln!("WARNING: cannot decrypt saved Remote Desktop login for VM {}: {}", login.vm_uuid, e);
                                login.password.clear();
                            }
                        }
                    } else {
                        legacy_plaintext = true;
                    }
                }
                for r in config.remotes.iter_mut().chain(config.remote_creds.iter_mut()) {
                    let id = r.vault_id();
                    for (what, field) in r.secrets_mut() {
                        if field.is_empty() {
                            continue;
                        }
                        if vault::is_encrypted(field) {
                            match vault::decrypt(&id, field) {
                                Ok(v) => *field = v,
                                Err(e) => {
                                    eprintln!("WARNING: cannot decrypt the {} of remote connection {}: {}", what, id, e);
                                    field.clear();
                                }
                            }
                        } else {
                            legacy_plaintext = true;
                        }
                    }
                }
                if legacy_plaintext {
                    let _ = config.save();
                }
                return config;
            }
        }

        // An existing but unreadable file is kept aside, never overwritten.
        if let Err(why) = read {
            let backup = path.with_extension(format!(
                "json.unreadable-{}",
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
            ));
            eprintln!("WARNING: cannot read {:?} ({}); moved to {:?}", path, why, backup);
            let _ = std::fs::rename(&path, &backup);
        }
        // New installation: empty configuration (no pools, no demo server).
        Self::default()
    }

    /// Persist the connection configuration to disk (owner read/write only).
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = Self::config_file_path();
        if READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(path);
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        // Passwords are never written in clear text: AES-256-GCM with a per-user master
        // key held in the OS keychain (see `vault`). If encryption is impossible the
        // password is not persisted at all (the user will be asked again).
        let mut on_disk = self.clone();
        for srv in &mut on_disk.servers {
            if srv.password.is_empty() {
                continue;
            }
            match vault::encrypt(&srv.id, &srv.password) {
                Ok(enc) => srv.password = enc,
                Err(e) => {
                    eprintln!("WARNING: password for '{}' not saved (encryption unavailable: {})", srv.id, e);
                    srv.password.clear();
                }
            }
        }

        for xo in &mut on_disk.xo_servers {
            for (what, field) in [("password", &mut xo.password), ("token", &mut xo.token)] {
                if field.is_empty() {
                    continue;
                }
                match vault::encrypt(&xo.id, field) {
                    Ok(enc) => *field = enc,
                    Err(e) => {
                        eprintln!("WARNING: {} for '{}' not saved (encryption unavailable: {})", what, xo.id, e);
                        field.clear();
                    }
                }
            }
        }

        for r in on_disk.remotes.iter_mut().chain(on_disk.remote_creds.iter_mut()) {
            let id = r.vault_id();
            for (what, field) in r.secrets_mut() {
                if field.is_empty() {
                    continue;
                }
                match vault::encrypt(&id, field) {
                    Ok(enc) => *field = enc,
                    Err(e) => {
                        eprintln!("WARNING: {} of remote connection {} not saved (encryption unavailable: {})", what, id, e);
                        field.clear();
                    }
                }
            }
        }

        // A Remote Desktop login whose password cannot be encrypted is not kept at all.
        on_disk.rdp_logins.retain_mut(|login| {
            if login.password.is_empty() {
                return true;
            }
            match vault::encrypt(&login.vault_id(), &login.password) {
                Ok(enc) => {
                    login.password = enc;
                    true
                }
                Err(e) => {
                    eprintln!("WARNING: Remote Desktop login for VM {} not saved (encryption unavailable: {})", login.vm_uuid, e);
                    false
                }
            }
        });

        let json = serde_json::to_string_pretty(&on_disk)
            .map_err(|e| format!("Failed to serialize connection config: {}", e))?;

        backup_before_write(&path, json.as_bytes());
        write_private_file(&path, json.as_bytes())
            .map_err(|e| format!("Failed to write configuration to {:?}: {}", path, e))?;

        Ok(path)
    }

    /// Get the currently active or default server connection profile.
    pub fn get_active_server(&self) -> Option<&ServerConnectionConfig> {
        if let Some(active_id) = &self.active_server_id {
            if let Some(srv) = self.servers.iter().find(|s| &s.id == active_id) {
                return Some(srv);
            }
        }
        self.servers.first()
    }

    /// Get mutable reference to active server.
    #[allow(dead_code)]
    pub fn get_active_server_mut(&mut self) -> Option<&mut ServerConnectionConfig> {
        let active_id = self.active_server_id.clone();
        if let Some(id) = active_id {
            if let Some(pos) = self.servers.iter().position(|s| s.id == id) {
                return Some(&mut self.servers[pos]);
            }
        }
        self.servers.first_mut()
    }

    /// Add a new server configuration or update existing one matching host and username.
    pub fn add_or_update_server(&mut self, mut server: ServerConnectionConfig) {
        if server.id.is_empty() {
            server.id = format!("srv_{}_{}", server.host.replace('.', "_"), server.port);
        }

        let id = server.id.clone();
        if let Some(pos) = self.servers.iter().position(|s| s.id == id || (s.host == server.host && s.port == server.port && s.username == server.username)) {
            self.servers[pos] = server;
        } else {
            self.servers.push(server);
        }
        self.active_server_id = Some(id);
    }

    /// Remove a saved server configuration by its ID.
    pub fn remove_server(&mut self, id: &str) {
        self.servers.retain(|s| s.id != id);
        if self.active_server_id.as_deref() == Some(id) {
            self.active_server_id = self.servers.first().map(|s| s.id.clone());
        }
    }
}

/// The saved configuration; `None` when there is none yet. A failure is tried again for a moment:
/// one failed read must not make the application start empty.
fn read_config(path: &std::path::Path) -> Result<Option<AppConfig>, String> {
    let mut why = String::new();
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(config) => return Ok(Some(config)),
                Err(e) => why = e.to_string(),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => why = e.to_string(),
        }
    }
    Err(why)
}

/// Set by screenshot runs (they show demo data): nothing is written to the configuration.
pub static READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Newest copies of the configuration always kept, and days for which the last copy is kept too.
const BACKUPS_NEWEST: usize = 10;
const BACKUPS_DAYS: usize = 14;

/// Copy the configuration about to be replaced to `backups/connections-<unix time>.json` next to
/// it (passwords stay encrypted). A failure is reported but never stops the save.
fn backup_before_write(path: &std::path::Path, new: &[u8]) {
    let Ok(old) = std::fs::read(path) else { return };
    if old.is_empty() || old == new {
        return;
    }
    let Some(dir) = path.parent().map(|p| p.join("backups")) else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // The sync saves every 30 seconds: spaced out, the newest copies reach further back
    if backup_times(&dir).iter().any(|t| now.saturating_sub(*t) < BACKUP_EVERY_SECS) {
        return;
    }
    let copy = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| write_private_file(&dir.join(format!("connections-{}.json", now)), &old));
    if let Err(e) = copy {
        eprintln!("WARNING: configuration backup not written in {:?}: {}", dir, e);
        return;
    }
    for t in backups_to_drop(backup_times(&dir)) {
        let _ = std::fs::remove_file(dir.join(format!("connections-{}.json", t)));
    }
}

const BACKUP_EVERY_SECS: u64 = 600;

/// Unix times of the backups in `dir`.
fn backup_times(dir: &std::path::Path) -> Vec<u64> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("connections-")?.strip_suffix(".json")?.parse().ok())
        .collect()
}

/// Backups (unix times) not worth keeping: neither among the newest, nor the last of a recent day.
fn backups_to_drop(mut times: Vec<u64>) -> Vec<u64> {
    times.sort_unstable_by(|a, b| b.cmp(a));
    let mut days: Vec<u64> = Vec::new();
    let mut drop = Vec::new();
    for (i, t) in times.into_iter().enumerate() {
        let day = t / 86_400;
        let last_of_day = !days.contains(&day) && days.len() < BACKUPS_DAYS;
        if last_of_day {
            days.push(day);
        }
        if i >= BACKUPS_NEWEST && !last_of_day {
            drop.push(t);
        }
    }
    drop
}

/// Configuration file of the running test (None = one in the temporary test directory).
/// Not an environment variable: once a test missed it and overwrote the real configuration.
#[cfg(test)]
pub static TEST_CONFIG_FILE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Tests that set `TEST_CONFIG_FILE` hold this lock, so they never run at the same time.
#[cfg(test)]
pub static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_and_remote_share_the_rdp_login() {
        let saved = |vm: &str, u: &str| RdpLogin { vm_uuid: vm.into(), username: u.into(), ..Default::default() };
        let conn = |vm: &str, u: &str, protocol| RemoteConnection { vm_uuid: vm.into(), username: u.into(), customer: "Acme".into(), protocol, ..Default::default() };
        let folder = RemoteConnection { folder: "Acme".into(), username: "folder".into(), password: "pw".into(), protocol: RemoteProtocol::Rdp, ..Default::default() };
        let remotes = [conn("a", "own", RemoteProtocol::Rdp), conn("b", "", RemoteProtocol::Rdp), conn("c", "root", RemoteProtocol::Ssh)];
        let m = shared_rdp_logins(&[saved("a", "old"), saved("c", "console"), saved("d", "only")], &remotes, &[folder]);
        assert_eq!(m["a"].username, "own");
        assert_eq!((m["b"].username.as_str(), m["b"].password.as_str()), ("folder", "pw"), "inherited from the folder");
        assert_eq!(m["c"].username, "console", "an SSH login is not a Remote Desktop login");
        assert_eq!(m["d"].username, "only");
    }

    #[test]
    fn tests_never_use_the_real_configuration() {
        let tmp = std::env::temp_dir();
        assert!(AppConfig::config_dir().starts_with(&tmp));
        assert!(AppConfig::config_file_path().starts_with(&tmp));
    }

    #[test]
    fn a_save_keeps_the_previous_configuration() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("inxpire_backup_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("connections.json");
        backup_before_write(&file, b"first");
        assert!(!dir.join("backups").exists(), "nothing to keep yet");
        std::fs::write(&file, "first").unwrap();
        backup_before_write(&file, b"first");
        assert!(!dir.join("backups").exists(), "no change, no copy");
        backup_before_write(&file, b"second");
        let kept: Vec<_> = std::fs::read_dir(dir.join("backups")).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read_to_string(kept[0].path()).unwrap(), "first");
        std::fs::write(&file, "second").unwrap();
        backup_before_write(&file, b"third");
        assert_eq!(std::fs::read_dir(dir.join("backups")).unwrap().count(), 1, "one copy every 10 minutes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_failed_read_does_not_empty_the_configuration() {
        let dir = std::env::temp_dir().join(format!("inxpire_read_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("connections.json");
        assert!(matches!(read_config(&file), Ok(None)), "new installation");
        std::fs::write(&file, "{ broken").unwrap();
        assert!(read_config(&file).is_err());
        let (f, good) = (file.clone(), serde_json::to_string(&AppConfig::default()).unwrap());
        let fixer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            write_private_file(&f, good.as_bytes()).unwrap();
        });
        assert!(matches!(read_config(&file), Ok(Some(_))), "readable a moment later");
        fixer.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_backups_are_thinned_out() {
        let day = 86_400;
        // 30 days, 20 copies a day
        let all: Vec<u64> = (0..30).flat_map(|d| (0..20).map(move |i| d * day + i)).collect();
        let drop = backups_to_drop(all.clone());
        let kept: Vec<u64> = all.into_iter().filter(|t| !drop.contains(t)).collect();
        assert_eq!(kept.len(), BACKUPS_NEWEST + BACKUPS_DAYS - 1);
        assert!(kept.contains(&(29 * day + 19)) && kept.contains(&(16 * day + 19)));
        assert!(backups_to_drop(vec![1, 2, 3]).is_empty());
    }

    #[test]
    fn test_password_goes_to_keychain_not_file() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("inxpire_cfg_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("connections.json");
        *TEST_CONFIG_FILE.lock().unwrap() = Some(file.clone());

        let mut cfg = AppConfig::default();
        cfg.servers.push(ServerConnectionConfig { id: "srv_test".into(), host: "10.0.0.1".into(), ..Default::default() });
        cfg.servers[0].password = "s3cr3t!".into();
        cfg.save().unwrap();

        let on_disk = std::fs::read_to_string(&file).unwrap();
        assert!(!on_disk.contains("s3cr3t!"), "password must not be written in clear text");
        assert!(on_disk.contains("enc:v1:"), "password must be stored encrypted");
        assert_eq!(AppConfig::load().servers[0].password, "s3cr3t!");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // Legacy plaintext file is migrated on load.
        let enc = cfg_password_field(&on_disk);
        std::fs::write(&file, on_disk.replace(&enc, "legacy-pw")).unwrap();
        let loaded = AppConfig::load();
        assert_eq!(loaded.servers[0].password, "legacy-pw");
        assert!(!std::fs::read_to_string(&file).unwrap().contains("legacy-pw"));

        assert!(std::fs::read_to_string(&file).unwrap().contains("enc:v1:"));

        *TEST_CONFIG_FILE.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_logins_are_inherited_by_the_nearest_folder() {
        let cred = |path: &str, p: RemoteProtocol, user: &str| RemoteConnection { id: RemoteConnection::cred_id(path, p), folder: path.into(), protocol: p, username: user.into(), password: "x".into(), ..Default::default() };
        let creds = vec![cred("ACME", RemoteProtocol::Ssh, "root"), cred("ACME/Site A", RemoteProtocol::Ssh, "admin"), cred("ACME", RemoteProtocol::Rdp, "ACME\\adm")];
        let c = RemoteConnection { customer: "ACME".into(), folder: "Site A/DB".into(), protocol: RemoteProtocol::Ssh, ..Default::default() };
        let (e, from) = c.with_inherited(&creds);
        assert_eq!((e.username.as_str(), from.as_deref()), ("admin", Some("ACME / Site A")));
        let (e, _) = RemoteConnection { protocol: RemoteProtocol::Rdp, ..c.clone() }.with_inherited(&creds);
        assert_eq!(e.username, "ACME\\adm");
        // own login wins; other customers inherit nothing
        let own = RemoteConnection { username: "me".into(), ..c.clone() };
        assert_eq!(own.with_inherited(&creds).0.username, "me");
        assert!(RemoteConnection { customer: "Other".into(), ..c }.with_inherited(&creds).1.is_none());
    }

    #[test]
    fn remote_secrets_are_encrypted() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("inxpire_remote_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        *TEST_CONFIG_FILE.lock().unwrap() = Some(dir.join("connections.json"));
        let mut cfg = AppConfig { hide_idle_tasks: true, palette: "teal".into(), glass: false, glass_transparency: 35, text_size: 120, dark_theme: true, ..Default::default() };
        cfg.remotes.push(RemoteConnection {
            id: "r1".into(),
            host: "srv01".into(),
            protocol: RemoteProtocol::Ssh,
            password: "Pw-remote".into(),
            private_key: "-----BEGIN OPENSSH PRIVATE KEY-----KEYDATA".into(),
            customer: "ACME".into(),
            folder: "Site A / DB".into(),
            ..Default::default()
        });
        cfg.save().unwrap();
        let on_disk = std::fs::read_to_string(AppConfig::config_file_path()).unwrap();
        assert!(!on_disk.contains("Pw-remote") && !on_disk.contains("KEYDATA"));
        let back = AppConfig::load();
        assert!(back.hide_idle_tasks);
        assert_eq!((back.palette.as_str(), back.glass, back.glass_transparency, back.text_size, back.dark_theme), ("teal", false, 35, 120, true));
        assert_eq!(back.remotes[0].password, "Pw-remote");
        assert_eq!(back.remotes[0].path(), vec!["ACME", "Site A", "DB"]);
        assert_eq!(back.remotes[0].port(), 22);
        assert!(!format!("{:?}", back.remotes[0]).contains("Pw-remote"));
        *TEST_CONFIG_FILE.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rdp_login_password_is_encrypted() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("inxpire_rdp_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        *TEST_CONFIG_FILE.lock().unwrap() = Some(dir.join("connections.json"));
        let mut cfg = AppConfig::default();
        cfg.rdp_logins.push(RdpLogin { vm_uuid: "u-1".into(), username: "Administrator".into(), domain: "LAB".into(), password: "Rdp-s3cret".into() });
        cfg.save().unwrap();
        let on_disk = std::fs::read_to_string(AppConfig::config_file_path()).unwrap();
        assert!(!on_disk.contains("Rdp-s3cret"));
        assert!(!format!("{:?}", cfg.rdp_logins[0]).contains("Rdp-s3cret"));
        assert_eq!(AppConfig::load().rdp_logins[0].password, "Rdp-s3cret");
        *TEST_CONFIG_FILE.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn cfg_password_field(json: &str) -> String {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["servers"][0]["password"].as_str().unwrap().to_string()
    }

    #[test]
    fn test_vault_roundtrip_and_binding() {
        let enc = vault::encrypt("srv_a", "pässwörd").unwrap();
        assert!(vault::is_encrypted(&enc));
        assert_eq!(vault::decrypt("srv_a", &enc).unwrap(), "pässwörd");
        // Bound to the server id (AAD) and tamper-evident.
        assert!(vault::decrypt("srv_b", &enc).is_err());
        let mut bad = enc.clone();
        bad.pop();
        bad.push(if enc.ends_with('A') { 'B' } else { 'A' });
        assert!(vault::decrypt("srv_a", &bad).is_err());
        // Random nonce: same input, different ciphertext.
        assert_ne!(enc, vault::encrypt("srv_a", "pässwörd").unwrap());
    }

    #[test]
    fn test_xo_password_encrypted_and_old_files_load() {
        // Files written before the XO integration have no `xo_servers`
        let old: AppConfig = serde_json::from_str(r#"{"servers":[],"active_server_id":null,"auto_connect_on_startup":true}"#).unwrap();
        assert!(old.xo_servers.is_empty());
        let x = XoServerConfig { id: "xo_a".into(), password: "xo-s3cret".into(), ..Default::default() };
        let enc = vault::encrypt(&x.id, &x.password).unwrap();
        assert!(vault::is_encrypted(&enc));
        assert_eq!(vault::decrypt("xo_a", &enc).unwrap(), "xo-s3cret");
    }

    #[test]
    fn glass_is_on_until_turned_off() {
        assert!(AppConfig::default().glass);
        let old = r#"{"servers":[],"active_server_id":null,"auto_connect_on_startup":true}"#;
        let old = serde_json::from_str::<AppConfig>(old).unwrap();
        assert!(old.glass && old.glass_transparency == crate::ui::theme::TRANSPARENCY && old.text_size == 100, "configuration of an older version");
    }

    #[test]
    fn test_server_config_defaults() {
        let srv = ServerConnectionConfig::default();
        assert!(srv.host.is_empty(), "no built-in server address");
        assert!(!srv.auto_connect);
        assert_eq!(srv.username, "root");
        assert_eq!(srv.port, 443);
        assert!(srv.verify_tls);
        assert!(srv.accept_self_signed);
    }

    #[test]
    fn test_app_config_add_update_remove() {
        let mut config = AppConfig {
            servers: Vec::new(),
            active_server_id: None,
            auto_connect_on_startup: true,
            xo_servers: Vec::new(),
            check_updates: true,
            sync: None,
            rdp_logins: Vec::new(),
            remotes: Vec::new(),
            remote_folders: Vec::new(),
            remote_creds: Vec::new(),
            dark_theme: false,
            palette: String::new(),
            hide_idle_tasks: false,
            guest_keyboard: String::new(),
            glass: false,
            glass_transparency: default_transparency(),
            text_size: default_text_size(),
            mcp: McpConfig::default(),
        };

        let srv1 = ServerConnectionConfig {
            id: "pool_1".into(),
            name: "Test Pool 1".into(),
            host: "10.0.0.1".into(),
            port: 443,
            username: "root".into(),
            password: "secret_password_123".into(),
            verify_tls: true,
            accept_self_signed: true,
            auto_connect: true,
            last_connected: None,
            kind: String::new(),
        };

        config.add_or_update_server(srv1.clone());
        assert_eq!(config.servers.len(), 1);
        assert_eq!(config.active_server_id.as_deref(), Some("pool_1"));
        assert_eq!(config.get_active_server().unwrap().password, "secret_password_123");

        // Update password
        let mut srv1_updated = srv1.clone();
        srv1_updated.password = "new_secret_456".into();
        config.add_or_update_server(srv1_updated);
        assert_eq!(config.servers.len(), 1);
        assert_eq!(config.get_active_server().unwrap().password, "new_secret_456");

        // Remove server
        config.remove_server("pool_1");
        assert_eq!(config.servers.len(), 0);
        assert_eq!(config.active_server_id, None);
    }

    #[test]
    fn test_config_serialization() {
        let default_config = AppConfig::default();
        let json = serde_json::to_string(&default_config).expect("Serialization failed");
        let deserialized: AppConfig = serde_json::from_str(&json).expect("Deserialization failed");
        // A new installation has no saved pools
        assert!(deserialized.servers.is_empty());
        assert_eq!(deserialized.active_server_id, None);
    }
}

/// Encryption of saved passwords.
///
/// - Cipher: AES-256-GCM, random 96-bit nonce per value, server id as associated data
///   (a ciphertext cannot be moved to another server entry).
/// - Stored as `enc:v1:<base64(nonce || ciphertext+tag)>` in `connections.json`.
/// - Master key (32 random bytes) lives in the OS credential store: Windows Credential
///   Manager, macOS Keychain, Linux Secret Service (GNOME Keyring / KWallet), entry
///   service "inxpire-xcp-control" / account "master-key".
/// - macOS: `master.key` (mode 0600) in the per-user config directory, because
///   keychain access is re-asked after every update without an Apple Developer ID
///   signature; a key found in the Keychain is moved to the file once.
/// - Fallback when no keychain exists (headless Linux): `master.key` in the per-user
///   config directory, mode 0600. This still keeps passwords out of the config file
///   (backups, copies, screenshots), but not away from an attacker running as the user.
pub mod vault {
    use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
    use aes_gcm::{Aes256Gcm, Key, Nonce};
    use base64::{engine::general_purpose::STANDARD as B64, Engine};

    const PREFIX: &str = "enc:v1:";

    pub fn is_encrypted(v: &str) -> bool {
        v.starts_with(PREFIX)
    }

    pub fn encrypt(server_id: &str, plaintext: &str) -> Result<String, String> {
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&master_key()?));
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ct = cipher
            .encrypt(&nonce, Payload { msg: plaintext.as_bytes(), aad: server_id.as_bytes() })
            .map_err(|_| "encryption failed".to_string())?;
        let mut blob = nonce.to_vec();
        blob.extend_from_slice(&ct);
        Ok(format!("{}{}", PREFIX, B64.encode(blob)))
    }

    pub fn decrypt(server_id: &str, value: &str) -> Result<String, String> {
        let blob = B64
            .decode(value.strip_prefix(PREFIX).ok_or("not an encrypted value")?)
            .map_err(|e| e.to_string())?;
        if blob.len() < 12 + 16 {
            return Err("ciphertext too short".into());
        }
        let (nonce, ct) = blob.split_at(12);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&master_key()?));
        let pt = cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: server_id.as_bytes() })
            .map_err(|_| "wrong master key or corrupted value".to_string())?;
        String::from_utf8(pt).map_err(|e| e.to_string())
    }

    // The keychain is bypassed in unit tests (fixed key): keep the crate referenced.
    #[cfg(test)]
    use keyring as _;

    /// Where the master key came from: 0 = not loaded yet, 1 = OS keychain, 2 = master.key file.
    static KEY_SOURCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    /// True when saved passwords are protected only by the `master.key` file
    /// (no OS keychain available, e.g. Linux without Secret Service).
    pub fn key_in_file() -> bool {
        KEY_SOURCE.load(std::sync::atomic::Ordering::Relaxed) == 2
    }

    #[cfg(test)]
    fn master_key() -> Result<[u8; 32], String> {
        // Unit tests never touch the real user keychain.
        Ok([7u8; 32])
    }

    #[cfg(not(test))]
    fn master_key() -> Result<[u8; 32], String> {
        use std::sync::OnceLock;
        static KEY: OnceLock<[u8; 32]> = OnceLock::new();
        if let Some(k) = KEY.get() {
            return Ok(*k);
        }
        let k = load_or_create_key()?;
        Ok(*KEY.get_or_init(|| k))
    }

    #[cfg(not(test))]
    fn decode_key(b64: &str) -> Result<[u8; 32], String> {
        B64.decode(b64.trim())
            .map_err(|e| e.to_string())?
            .try_into()
            .map_err(|_| "master key has wrong length".to_string())
    }

    #[cfg(not(test))]
    #[cfg_attr(target_os = "macos", allow(unreachable_code))]
    fn load_or_create_key() -> Result<[u8; 32], String> {
        const SERVICE: &str = "inxpire-xcp-control";
        const ACCOUNT: &str = "master-key";
        let key_file = super::AppConfig::config_dir().join("master.key");
        let entry = keyring::Entry::new(SERVICE, ACCOUNT);

        // macOS: the key lives in master.key (0600). Keychain items are bound to
        // the app's code signature through their partition list; without an Apple
        // Developer ID that is the binary's cdhash, which changes with every build,
        // so every update asked for the login password again (twice). A key already
        // in the keychain is read one last time and moved to the file.
        #[cfg(target_os = "macos")]
        {
            if let Ok(b64) = std::fs::read_to_string(&key_file) {
                KEY_SOURCE.store(2, std::sync::atomic::Ordering::Relaxed);
                return decode_key(&b64);
            }
            if let Ok(e) = &entry {
                match e.get_password() {
                    Ok(b64) => {
                        let key = decode_key(&b64)?;
                        // Only switch to the file once it holds exactly this key.
                        if super::write_private_file(&key_file, b64.trim().as_bytes()).is_ok()
                            && std::fs::read_to_string(&key_file).ok().as_deref() == Some(b64.trim())
                        {
                            let _ = e.delete_credential();
                            KEY_SOURCE.store(2, std::sync::atomic::Ordering::Relaxed);
                        } else {
                            KEY_SOURCE.store(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        return Ok(key);
                    }
                    Err(keyring::Error::NoEntry) => {}
                    // Locked or denied: never mint a new key, saved passwords would be lost.
                    Err(err) => return Err(format!("OS keychain locked or access denied: {}", err)),
                }
            }
            let key: [u8; 32] = Aes256Gcm::generate_key(&mut OsRng).into();
            super::write_private_file(&key_file, B64.encode(key).as_bytes())?;
            KEY_SOURCE.store(2, std::sync::atomic::Ordering::Relaxed);
            return Ok(key);
        }

        // 1. Existing key in the OS keychain.
        let mut keychain_locked: Option<String> = None;
        if let Ok(e) = &entry {
            match e.get_password() {
                Ok(b64) => {
                    KEY_SOURCE.store(1, std::sync::atomic::Ordering::Relaxed);
                    return decode_key(&b64);
                }
                Err(keyring::Error::NoEntry) => {}
                // Keychain exists but is locked or access was denied.
                Err(keyring::Error::NoStorageAccess(err)) => keychain_locked = Some(err.to_string()),
                // macOS / Windows always have a keychain: any other error (e.g. macOS
                // errSecInteractionNotAllowed when started from an SSH session) means it
                // is temporarily unusable, not missing.
                Err(err) if cfg!(any(target_os = "macos", windows)) => keychain_locked = Some(err.to_string()),
                // Linux without Secret Service: no usable keychain, use the file.
                Err(_) => {}
            }
        }

        // 2. Existing fallback key file.
        if let Ok(b64) = std::fs::read_to_string(&key_file) {
            KEY_SOURCE.store(2, std::sync::atomic::Ordering::Relaxed);
            return decode_key(&b64);
        }

        // Do NOT mint a new key while the keychain is locked, or every password saved
        // with the real key would become unreadable.
        if let Some(err) = keychain_locked {
            return Err(format!("OS keychain locked or access denied: {}", err));
        }

        // 3. First run: create a new random key.
        let key: [u8; 32] = Aes256Gcm::generate_key(&mut OsRng).into();
        let b64 = B64.encode(key);
        if let Ok(e) = &entry {
            if e.set_password(&b64).is_ok() && e.get_password().ok().as_deref() == Some(b64.as_str()) {
                KEY_SOURCE.store(1, std::sync::atomic::Ordering::Relaxed);
                return Ok(key);
            }
        }
        super::write_private_file(&key_file, b64.as_bytes())?;
        KEY_SOURCE.store(2, std::sync::atomic::Ordering::Relaxed);
        eprintln!("WARNING: no OS keychain available; master key stored in {:?} (mode 0600)", key_file);
        Ok(key)
    }
}

/// Restrict a file to its owner (0600 on Unix). On Windows %APPDATA% is already per-user.
pub fn restrict_permissions(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let _ = path;
    Ok(())
}

/// Atomically write a file that must only be readable by the current user.
pub fn write_private_file(path: &std::path::Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    // Unique name and create_new: a file or link left at a fixed ".tmp" name
    // (e.g. config dir pointed at a shared folder) is never written through.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), nanos));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(data).map_err(|e| e.to_string())?;
        f.sync_all().ok();
    }
    restrict_permissions(&tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}
