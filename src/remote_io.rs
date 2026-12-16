//! Export / import of the Remote tree.
//!
//! - Own format (`.ihcremote`, JSON): folders, connections and folder logins.
//!   Without credentials the passwords, private keys and key passphrases are
//!   left out (user names stay). With credentials the whole content is
//!   encrypted with a passphrase chosen at export: Argon2id key, AES-256-GCM,
//!   the header authenticated as associated data. A file is never written
//!   with secrets in clear.
//! - Remmina: `.remmina` files (passwords are kept by Remmina in its own
//!   keyring / key, so they are not imported).
//! - Devolutions Remote Desktop Manager: `.rdm` XML export and CSV export
//!   (the CSV also covers mRemoteNG and other tools with a header row).

use crate::config::{RemoteConnection, RemoteProtocol};
use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};

pub const FORMAT: &str = "ihc-remote-export";
const VERSION: u32 = 1;
pub const EXTENSION: &str = "ihcremote";
pub const MIN_PASSPHRASE: usize = 8;
const M_COST: u32 = 64 * 1024;
const T_COST: u32 = 3;
const P_COST: u32 = 1;

/// What is exported / imported: folder paths ("Customer/Site"), connections
/// and folder logins (`RemoteConnection` with `folder` = path).
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ExportSet {
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub connections: Vec<RemoteConnection>,
    #[serde(default)]
    pub creds: Vec<RemoteConnection>,
}

impl ExportSet {
    pub fn has_secrets(&self) -> bool {
        self.connections.iter().chain(&self.creds).any(|c| !c.password.is_empty() || !c.private_key.is_empty() || !c.key_passphrase.is_empty())
    }
}

/// File body: plain (`set`) or encrypted (`data`).
#[derive(Serialize, Deserialize)]
struct FileBody {
    format: String,
    version: u32,
    #[serde(default)]
    exported_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    set: Option<ExportSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kdf: Option<String>,
    #[serde(default)]
    m_cost: u32,
    #[serde(default)]
    t_cost: u32,
    #[serde(default)]
    p_cost: u32,
    #[serde(default)]
    salt: String,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    data: String,
}

impl FileBody {
    fn aad(&self) -> String {
        format!("{}|{}|{}|{}|{}|{}", self.format, self.version, self.m_cost, self.t_cost, self.p_cost, self.salt)
    }
}

fn in_folder(path: &[String], scope: &[String]) -> bool {
    path.starts_with(scope)
}

fn split(p: &str) -> Vec<String> {
    p.split('/').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// The part of the tree under `scope` (empty = all). Links to hypervisor VMs
/// are local to this PC and left out.
pub fn select(remotes: &[RemoteConnection], folders: &[String], creds: &[RemoteConnection], scope: &[String]) -> ExportSet {
    let mut connections: Vec<RemoteConnection> = remotes.iter().filter(|c| in_folder(&c.path(), scope)).cloned().collect();
    for c in connections.iter_mut() {
        c.vm_uuid.clear();
    }
    let folders = folders.iter().filter(|f| in_folder(&split(f), scope)).cloned().collect();
    let creds = creds.iter().filter(|c| in_folder(&split(&c.folder), scope)).cloned().collect();
    ExportSet { folders, connections, creds }
}

/// Passwords, private keys and key passphrases removed; folder logins left
/// with nothing are dropped.
pub fn strip_secrets(set: &mut ExportSet) {
    for c in set.connections.iter_mut().chain(set.creds.iter_mut()) {
        c.password.clear();
        c.private_key.clear();
        c.key_passphrase.clear();
    }
    set.creds.retain(|c| !c.username.is_empty());
}

fn derive(pass: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32], String> {
    let params = argon2::Params::new(m, t, p, Some(32)).map_err(|e| e.to_string())?;
    let mut out = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, &mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// File text. With secrets in `set` a passphrase is required and the content
/// is encrypted; without, `passphrase` may still be given to encrypt it.
pub fn write(set: &ExportSet, passphrase: Option<&str>) -> Result<String, String> {
    let by = format!("{} {}", crate::branding::PRODUCT_NAME, env!("CARGO_PKG_VERSION"));
    let body = match passphrase {
        None => {
            if set.has_secrets() {
                return Err("Credentials are exported only in an encrypted file: choose a passphrase.".into());
            }
            FileBody { format: FORMAT.into(), version: VERSION, exported_by: by, set: Some(set.clone()), kdf: None, m_cost: 0, t_cost: 0, p_cost: 0, salt: String::new(), nonce: String::new(), data: String::new() }
        }
        Some(pass) => {
            if pass.chars().count() < MIN_PASSPHRASE {
                return Err(format!("The passphrase must be at least {} characters long.", MIN_PASSPHRASE));
            }
            let a = Aes256Gcm::generate_nonce(&mut OsRng);
            let b = Aes256Gcm::generate_nonce(&mut OsRng);
            let mut salt = [0u8; 16];
            salt[..12].copy_from_slice(&a);
            salt[12..].copy_from_slice(&b[..4]);
            let mut body = FileBody {
                format: FORMAT.into(),
                version: VERSION,
                exported_by: by,
                set: None,
                kdf: Some("argon2id".into()),
                m_cost: M_COST,
                t_cost: T_COST,
                p_cost: P_COST,
                salt: B64.encode(salt),
                nonce: String::new(),
                data: String::new(),
            };
            let key = derive(pass, &salt, M_COST, T_COST, P_COST)?;
            let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
            let plain = serde_json::to_vec(set).map_err(|e| e.to_string())?;
            let aad = body.aad();
            let data = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key))
                .encrypt(&nonce, Payload { msg: &plain, aad: aad.as_bytes() })
                .map_err(|_| "encryption failed".to_string())?;
            body.nonce = B64.encode(nonce);
            body.data = B64.encode(data);
            body
        }
    };
    serde_json::to_string_pretty(&body).map_err(|e| e.to_string())
}

/// Reading an own-format file.
pub enum Read {
    Set(ExportSet),
    /// Encrypted: ask the passphrase and call `read` again with it
    NeedPassphrase,
}

pub fn is_own_format(text: &str) -> bool {
    text.trim_start().starts_with('{') && text.contains(FORMAT)
}

pub fn read(text: &str, passphrase: Option<&str>) -> Result<Read, String> {
    let body: FileBody = serde_json::from_str(text).map_err(|_| "Not a Remote export file.".to_string())?;
    if body.format != FORMAT {
        return Err("Not a Remote export file.".into());
    }
    if body.version > VERSION {
        return Err("The file was written by a newer version of the app: update it first.".into());
    }
    if let Some(set) = body.set {
        return Ok(Read::Set(set));
    }
    if body.kdf.as_deref() != Some("argon2id") {
        return Err("Unsupported encryption in the file.".into());
    }
    if body.m_cost > 1024 * 1024 || body.t_cost > 20 || body.p_cost > 16 {
        return Err("The file has invalid key parameters.".into());
    }
    let Some(pass) = passphrase else { return Ok(Read::NeedPassphrase) };
    let salt = B64.decode(&body.salt).map_err(|_| "The file is damaged.".to_string())?;
    let nonce = B64.decode(&body.nonce).map_err(|_| "The file is damaged.".to_string())?;
    let data = B64.decode(&body.data).map_err(|_| "The file is damaged.".to_string())?;
    if nonce.len() != 12 {
        return Err("The file is damaged.".into());
    }
    let key = derive(pass, &salt, body.m_cost, body.t_cost, body.p_cost)?;
    let aad = body.aad();
    let plain = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key))
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: &data, aad: aad.as_bytes() })
        .map_err(|_| "Wrong passphrase, or the file is damaged.".to_string())?;
    serde_json::from_slice(&plain).map(Read::Set).map_err(|e| format!("The file is damaged: {}", e))
}

// ---------------------------------------------------------------- other tools

/// Result of reading another tool's export.
#[derive(Default)]
pub struct Foreign {
    pub set: ExportSet,
    /// Entries of a kind the Remote tab does not open (web, SPICE, ...)
    pub unsupported: usize,
    /// The source had passwords that could not be read (encrypted by that tool)
    pub passwords_lost: bool,
}

/// Connection in the folder `path` (first part = customer).
fn placed(mut c: RemoteConnection, path: &[String]) -> RemoteConnection {
    c.customer = path.first().cloned().unwrap_or_default();
    c.folder = path.iter().skip(1).cloned().collect::<Vec<_>>().join("/");
    c
}

fn group_path(g: &str) -> Vec<String> {
    g.split(['/', '\\']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// `host`, `host:port`, `[v6]:port`, `rdp://host:port/` -> (host, port).
fn host_port(s: &str) -> (String, u16) {
    let s = s.trim();
    let s = s.split_once("://").map(|(_, r)| r).unwrap_or(s);
    let s = s.split('/').next().unwrap_or(s);
    let s = s.rsplit_once('@').map(|(_, h)| h).unwrap_or(s);
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((h, p)) = rest.split_once(']') {
            return (h.to_string(), p.trim_start_matches(':').parse().unwrap_or(0));
        }
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h.to_string(), p.parse().unwrap_or(0)),
        _ => (s.to_string(), 0),
    }
}

fn protocol_of(kind: &str) -> Option<RemoteProtocol> {
    let k = kind.trim().to_ascii_lowercase();
    if k.contains("rdp") || k == "remote desktop" || k == "rdpconfigured" {
        Some(RemoteProtocol::Rdp)
    } else if k.contains("vnc") {
        Some(RemoteProtocol::Vnc)
    } else if k.contains("ssh") || k.contains("putty") || k == "terminal" {
        Some(RemoteProtocol::Ssh)
    } else {
        None
    }
}

/// Remmina profiles (`.remmina`, INI with a `[remmina]` section).
pub fn from_remmina(files: &[String]) -> Foreign {
    let mut out = Foreign::default();
    for text in files {
        let mut kv = std::collections::HashMap::new();
        let mut in_section = false;
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_section = l.eq_ignore_ascii_case("[remmina]");
                continue;
            }
            if in_section {
                if let Some((k, v)) = l.split_once('=') {
                    kv.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
        }
        let get = |k: &str| kv.get(k).cloned().unwrap_or_default();
        let proto = match get("protocol").to_ascii_uppercase().as_str() {
            "RDP" => RemoteProtocol::Rdp,
            "VNC" => RemoteProtocol::Vnc,
            "SSH" => RemoteProtocol::Ssh,
            _ => {
                out.unsupported += 1;
                continue;
            }
        };
        let (host, mut port) = host_port(&get("server"));
        if host.is_empty() {
            out.unsupported += 1;
            continue;
        }
        // VNC "host:1" is display 1
        if proto == RemoteProtocol::Vnc && port > 0 && port < 100 {
            port += 5900;
        }
        let pw = get("password");
        if !pw.is_empty() && pw != "." {
            out.passwords_lost = true;
        }
        let user = if proto == RemoteProtocol::Ssh && !get("ssh_username").is_empty() && get("username").is_empty() { get("ssh_username") } else { get("username") };
        let c = RemoteConnection {
            name: get("name"),
            host,
            port,
            protocol: proto,
            username: user,
            domain: get("domain"),
            ..Default::default()
        };
        let path = group_path(&get("group"));
        add_folder(&mut out.set, &path);
        out.set.connections.push(placed(c, &path));
    }
    out
}

fn add_folder(set: &mut ExportSet, path: &[String]) {
    let s = path.join("/");
    if !s.is_empty() && !set.folders.contains(&s) {
        set.folders.push(s);
    }
}

fn local(n: &roxmltree::Node) -> String {
    n.tag_name().name().to_ascii_lowercase()
}

/// First text of an element named like one of `names` under `n`, not looking
/// into nested connections.
fn find_text(n: roxmltree::Node, names: &[&str]) -> String {
    for name in names {
        for d in n.descendants().skip(1) {
            if d.is_element() && local(&d) == *name && !d.ancestors().skip(1).take_while(|a| *a != n).any(|a| local(&a) == "connection") {
                if let Some(t) = d.text().map(str::trim).filter(|t| !t.is_empty()) {
                    return t.to_string();
                }
            }
        }
    }
    String::new()
}

/// Devolutions Remote Desktop Manager `.rdm` (XML) export.
pub fn from_rdm_xml(text: &str) -> Result<Foreign, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("Not a Remote Desktop Manager export: {}", e))?;
    let mut out = Foreign::default();
    for n in doc.descendants().filter(|n| n.is_element() && local(n) == "connection") {
        let kind = find_text(n, &["connectiontype"]);
        if kind.is_empty() {
            continue;
        }
        let name = find_text(n, &["name"]);
        let group = group_path(&find_text(n, &["group"]));
        let k = kind.to_ascii_lowercase();
        if matches!(k.as_str(), "group" | "folder" | "customer" | "site" | "company" | "domain" | "database" | "device" | "server" | "workstation") {
            // Folder entry: its Group is its own full path (older exports: the parent)
            let mut p = group.clone();
            if p.last() != Some(&name) && !name.is_empty() {
                p.push(name);
            }
            add_folder(&mut out.set, &p);
            continue;
        }
        let Some(proto) = protocol_of(&kind) else {
            out.unsupported += 1;
            continue;
        };
        let raw = find_text(n, &["url", "host", "hostname", "computername", "server"]);
        let (host, mut port) = host_port(&raw);
        if host.is_empty() {
            out.unsupported += 1;
            continue;
        }
        if port == 0 {
            port = find_text(n, &["port", "hostport"]).parse().unwrap_or(0);
        }
        if port == proto.default_port() {
            port = 0;
        }
        if !find_text(n, &["safepassword", "password"]).is_empty() {
            out.passwords_lost = true;
        }
        let c = RemoteConnection {
            name,
            host,
            port,
            protocol: proto,
            username: find_text(n, &["username", "user"]),
            domain: find_text(n, &["domain"]),
            description: find_text(n, &["description"]),
            ..Default::default()
        };
        add_folder(&mut out.set, &group);
        out.set.connections.push(placed(c, &group));
    }
    if out.set.connections.is_empty() && out.set.folders.is_empty() && out.unsupported == 0 {
        return Err("No connection found in the file.".into());
    }
    Ok(out)
}

/// One CSV line, with "quoted, fields" and "" escapes.
fn csv_fields(line: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).collect()
}

/// CSV with a header row (Remote Desktop Manager, mRemoteNG, spreadsheets).
pub fn from_csv(text: &str) -> Result<Foreign, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = lines.next().ok_or("The file is empty.")?;
    let sep = [',', ';', '\t'].into_iter().max_by_key(|s| header.matches(*s).count()).unwrap_or(',');
    let cols: Vec<String> = csv_fields(header, sep).iter().map(|h| h.to_ascii_lowercase().replace([' ', '_', '-'], "")).collect();
    let col = |names: &[&str]| names.iter().find_map(|n| cols.iter().position(|c| c == n));
    let c_host = col(&["host", "hostname", "url", "server", "computername", "address", "ip"]).ok_or("No host column (Host, Hostname, Url, Server...) in the header.")?;
    let c_name = col(&["name", "connectionname", "displayname"]);
    let c_group = col(&["group", "folder", "path", "container", "groupname"]);
    let c_kind = col(&["connectiontype", "protocol", "type", "kind"]);
    let c_user = col(&["username", "user", "login"]);
    let c_pass = col(&["password"]);
    let c_domain = col(&["domain"]);
    let c_port = col(&["port"]);
    let c_desc = col(&["description", "comment", "notes"]);
    let mut out = Foreign::default();
    for line in lines {
        let f = csv_fields(line, sep);
        let get = |c: Option<usize>| c.and_then(|i| f.get(i)).cloned().unwrap_or_default();
        let (host, mut port) = host_port(&get(Some(c_host)));
        let kind = get(c_kind);
        if host.is_empty() {
            if protocol_of(&kind).is_none() && !kind.is_empty() {
                // a folder row
                let mut p = group_path(&get(c_group));
                let n = get(c_name);
                if !n.is_empty() && p.last() != Some(&n) {
                    p.push(n);
                }
                add_folder(&mut out.set, &p);
            }
            continue;
        }
        if port == 0 {
            port = get(c_port).parse().unwrap_or(0);
        }
        let proto = if kind.is_empty() {
            match port {
                22 => Some(RemoteProtocol::Ssh),
                5900..=5999 => Some(RemoteProtocol::Vnc),
                _ => Some(RemoteProtocol::Rdp),
            }
        } else {
            protocol_of(&kind)
        };
        let Some(proto) = proto else {
            out.unsupported += 1;
            continue;
        };
        if port == proto.default_port() {
            port = 0;
        }
        let path = group_path(&get(c_group));
        let c = RemoteConnection {
            name: get(c_name),
            host,
            port,
            protocol: proto,
            username: get(c_user),
            password: get(c_pass),
            domain: get(c_domain),
            description: get(c_desc),
            ..Default::default()
        };
        add_folder(&mut out.set, &path);
        out.set.connections.push(placed(c, &path));
    }
    Ok(out)
}

/// Read any supported file by its content (and name).
pub enum Parsed {
    Own(Read),
    Foreign(Foreign),
}

pub fn parse_any(name: &str, text: &str, passphrase: Option<&str>) -> Result<Parsed, String> {
    let lower = name.to_ascii_lowercase();
    if is_own_format(text) {
        return read(text, passphrase).map(Parsed::Own);
    }
    if lower.ends_with(".remmina") || text.contains("[remmina]") {
        return Ok(Parsed::Foreign(from_remmina(&[text.to_string()])));
    }
    if text.trim_start().starts_with('<') {
        return from_rdm_xml(text).map(Parsed::Foreign);
    }
    if lower.ends_with(".csv") || lower.ends_with(".txt") || text.lines().next().map(|l| l.contains(',') || l.contains(';') || l.contains('\t')).unwrap_or(false) {
        return from_csv(text).map(Parsed::Foreign);
    }
    Err(format!("{}: unknown format (supported: .{}, .remmina, Remote Desktop Manager .rdm / .xml / .csv)", name, EXTENSION))
}

// ---------------------------------------------------------------- merge

/// Same machine: protocol, host and port (wherever it is in the tree).
fn same(a: &RemoteConnection, b: &RemoteConnection) -> bool {
    a.protocol == b.protocol && a.host.trim().eq_ignore_ascii_case(b.host.trim()) && a.port() == b.port()
}

/// What to do with an imported connection that is already in the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dup {
    /// Leave the existing one as it is
    Skip,
    /// Update the existing one (it keeps its place; empty logins in the file
    /// do not erase the ones set)
    Replace,
    /// Add the imported one as well
    Keep,
}

/// `set.connections` put under `under` (empty = as in the file).
fn reroot(c: &RemoteConnection, under: &[String]) -> RemoteConnection {
    let mut p = under.to_vec();
    p.extend(c.path().into_iter().filter(|s| s != crate::ui::remote::NO_CUSTOMER));
    let mut n = c.clone();
    n.customer = p.first().cloned().unwrap_or_default();
    n.folder = p.iter().skip(1).cloned().collect::<Vec<_>>().join("/");
    n.vm_uuid.clear();
    n
}

/// For each imported connection, the index of the existing one it duplicates.
pub fn duplicates(remotes: &[RemoteConnection], set: &ExportSet) -> Vec<Option<usize>> {
    set.connections.iter().map(|c| remotes.iter().position(|r| same(r, c))).collect()
}

/// Result of an import into the current tree.
pub struct Merged {
    pub remotes: Vec<RemoteConnection>,
    pub folders: Vec<String>,
    pub creds: Vec<RemoteConnection>,
    pub added: usize,
    pub replaced: usize,
    pub skipped: usize,
}

/// `set` put under the folder `under` and added to the tree, with new ids.
/// `choice(i)` decides for imported connection `i` when it duplicates an
/// existing one. Folder logins already set for a folder and protocol are kept.
pub fn merge(remotes: &[RemoteConnection], folders: &[String], creds: &[RemoteConnection], set: &ExportSet, under: &[String], choice: &dyn Fn(usize) -> Dup) -> Merged {
    let dups = duplicates(remotes, set);
    let mut rs = remotes.to_vec();
    let mut fs = folders.to_vec();
    let mut cs = creds.to_vec();
    let (mut added, mut replaced, mut skipped) = (0, 0, 0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    for f in &set.folders {
        let mut p = under.to_vec();
        p.extend(split(f));
        let s = p.join("/");
        if !s.is_empty() && !fs.contains(&s) {
            fs.push(s);
        }
    }
    for (i, c) in set.connections.iter().enumerate() {
        let n = reroot(c, under);
        match dups[i].map(|e| (e, choice(i))) {
            Some((_, Dup::Skip)) => skipped += 1,
            Some((e, Dup::Replace)) => {
                let r = &mut rs[e];
                r.name = n.name.clone();
                r.host = n.host.clone();
                r.port = n.port;
                r.protocol = n.protocol;
                if !n.description.is_empty() {
                    r.description = n.description.clone();
                }
                for t in &n.tags {
                    if !r.tags.contains(t) {
                        r.tags.push(t.clone());
                    }
                }
                for (dst, src) in [
                    (&mut r.username, &n.username),
                    (&mut r.domain, &n.domain),
                    (&mut r.password, &n.password),
                    (&mut r.private_key, &n.private_key),
                    (&mut r.key_passphrase, &n.key_passphrase),
                ] {
                    if !src.is_empty() {
                        *dst = src.clone();
                    }
                }
                replaced += 1;
            }
            _ => {
                let mut n = n;
                n.id = format!("rm_{:x}_{}", stamp, i);
                rs.push(n);
                added += 1;
            }
        }
    }
    for c in &set.creds {
        let mut p = under.to_vec();
        p.extend(split(&c.folder));
        let p = p.join("/");
        if p.is_empty() || cs.iter().any(|x| x.folder == p && x.protocol == c.protocol) {
            continue;
        }
        let mut n = c.clone();
        n.folder = p.clone();
        n.id = RemoteConnection::cred_id(&p, n.protocol);
        cs.push(n);
    }
    Merged { remotes: rs, folders: fs, creds: cs, added, replaced, skipped }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(name: &str, customer: &str, folder: &str, proto: RemoteProtocol) -> RemoteConnection {
        RemoteConnection { id: name.into(), name: name.into(), host: format!("{}.lan", name), protocol: proto, customer: customer.into(), folder: folder.into(), username: "admin".into(), password: "s3cret".into(), ..Default::default() }
    }

    #[test]
    fn export_without_credentials_has_no_secrets() {
        let rs = vec![conn("a", "Acme", "Site", RemoteProtocol::Rdp), conn("b", "Other", "", RemoteProtocol::Ssh)];
        let creds = vec![RemoteConnection { id: "cred:Acme|SSH".into(), folder: "Acme".into(), protocol: RemoteProtocol::Ssh, password: "x".into(), ..Default::default() }];
        let mut set = select(&rs, &["Acme/Site".into(), "Other".into()], &creds, &["Acme".to_string()]);
        assert_eq!(set.connections.len(), 1);
        assert_eq!(set.folders, vec!["Acme/Site".to_string()]);
        assert!(write(&set, None).is_err(), "secrets never in clear");
        strip_secrets(&mut set);
        assert!(set.creds.is_empty(), "a folder login with only a password is dropped");
        let text = write(&set, None).unwrap();
        assert!(!text.contains("s3cret"));
        let Read::Set(back) = read(&text, None).unwrap() else { panic!() };
        assert_eq!((back.connections[0].username.as_str(), back.connections[0].password.as_str()), ("admin", ""));
    }

    #[test]
    fn encrypted_export_round_trips() {
        let set = ExportSet { connections: vec![conn("a", "Acme", "", RemoteProtocol::Rdp)], ..Default::default() };
        assert!(write(&set, Some("short")).is_err());
        let text = write(&set, Some("correct horse")).unwrap();
        assert!(!text.contains("s3cret") && !text.contains("a.lan"));
        assert!(matches!(read(&text, None).unwrap(), Read::NeedPassphrase));
        assert!(read(&text, Some("wrong passphrase")).is_err());
        let Read::Set(back) = read(&text, Some("correct horse")).unwrap() else { panic!() };
        assert_eq!(back.connections[0].password, "s3cret");
        // a changed header breaks the authentication
        let tampered = text.replace("\"t_cost\": 3", "\"t_cost\": 2");
        assert!(read(&tampered, Some("correct horse")).is_err());
    }

    #[test]
    fn remmina_profiles() {
        let rdp = "[remmina]\nname=DC01\nprotocol=RDP\nserver=10.1.2.3:3390\nusername=administrator\ndomain=CORP\ngroup=Acme/Servers\npassword=abc==\n";
        let vnc = "[remmina]\nname=Lab\nprotocol=VNC\nserver=lab.local:1\n";
        let web = "[remmina]\nname=W\nprotocol=WWW\nserver=x\n";
        let f = from_remmina(&[rdp.into(), vnc.into(), web.into()]);
        assert_eq!((f.set.connections.len(), f.unsupported, f.passwords_lost), (2, 1, true));
        let c = &f.set.connections[0];
        assert_eq!((c.host.as_str(), c.port, c.customer.as_str(), c.folder.as_str(), c.domain.as_str()), ("10.1.2.3", 3390, "Acme", "Servers", "CORP"));
        assert_eq!(f.set.connections[1].port, 5901);
    }

    #[test]
    fn rdm_xml_export() {
        let x = r#"<?xml version="1.0"?>
<RDMExport><Connections>
  <Connection><ConnectionType>Group</ConnectionType><Name>Servers</Name><Group>Acme\Servers</Group></Connection>
  <Connection><ConnectionType>RDPConfigured</ConnectionType><Name>DC01</Name><Group>Acme\Servers</Group><Url>dc01.acme.local</Url>
    <RDP><UserName>admin</UserName><Domain>ACME</Domain><SafePassword>enc</SafePassword></RDP></Connection>
  <Connection><ConnectionType>SSHShell</ConnectionType><Name>fw</Name><Group>Acme</Group><Terminal><Host>fw.acme.local</Host><HostPort>2222</HostPort><Username>root</Username></Terminal></Connection>
  <Connection><ConnectionType>WebBrowser</ConnectionType><Name>portal</Name><Url>https://x</Url></Connection>
</Connections></RDMExport>"#;
        let f = from_rdm_xml(x).unwrap();
        assert_eq!((f.set.connections.len(), f.unsupported, f.passwords_lost), (2, 1, true));
        assert_eq!(f.set.folders, vec!["Acme/Servers".to_string(), "Acme".to_string()]);
        let dc = &f.set.connections[0];
        assert_eq!((dc.protocol, dc.customer.as_str(), dc.folder.as_str(), dc.username.as_str(), dc.domain.as_str()), (RemoteProtocol::Rdp, "Acme", "Servers", "admin", "ACME"));
        let fw = &f.set.connections[1];
        assert_eq!((fw.protocol, fw.port, fw.username.as_str()), (RemoteProtocol::Ssh, 2222, "root"));
    }

    #[test]
    fn csv_exports() {
        let rdm = "Name,Group,ConnectionType,Host,Port,UserName,Domain,Description\n\"DC, main\",Acme\\Servers,RDP (Microsoft Remote Desktop),dc01,3389,admin,ACME,\"say \"\"hi\"\"\"\nfw,Acme,SSH Shell,fw,22,root,,\n";
        let f = from_csv(rdm).unwrap();
        assert_eq!(f.set.connections.len(), 2);
        let c = &f.set.connections[0];
        assert_eq!((c.name.as_str(), c.port, c.folder.as_str(), c.description.as_str()), ("DC, main", 0, "Servers", "say \"hi\""));
        assert_eq!(f.set.connections[1].protocol, RemoteProtocol::Ssh);
        let mremote = "Name;Folder;Hostname;Protocol;Username;Port\nweb;Lab;10.0.0.5;SSH2;ubuntu;22\nvnc1;Lab;10.0.0.6;VNC;;5901\n";
        let f = from_csv(mremote).unwrap();
        assert_eq!((f.set.connections[0].protocol, f.set.connections[1].port), (RemoteProtocol::Ssh, 5901));
        assert!(from_csv("Name,Foo\na,b\n").is_err());
    }

    #[test]
    fn merge_asks_for_duplicates() {
        let mut old = conn("a", "Acme", "Old place", RemoteProtocol::Rdp);
        old.password = "keep".into();
        let existing = vec![old];
        let mut incoming = conn("a", "Acme", "", RemoteProtocol::Rdp);
        incoming.name = "a renamed".into();
        incoming.password.clear();
        let set = ExportSet { folders: vec!["Acme/New".into()], connections: vec![incoming, conn("b", "Acme", "New", RemoteProtocol::Ssh)], creds: vec![] };
        assert_eq!(duplicates(&existing, &set), vec![Some(0), None], "same host, protocol and port in another folder");

        let m = merge(&existing, &[], &[], &set, &[], &|_| Dup::Skip);
        assert_eq!((m.added, m.replaced, m.skipped, m.remotes.len()), (1, 0, 1, 2));
        assert_ne!(m.remotes[1].id, "b", "new ids");

        let m = merge(&existing, &[], &[], &set, &[], &|_| Dup::Replace);
        assert_eq!((m.added, m.replaced, m.remotes.len()), (1, 1, 2));
        let r = &m.remotes[0];
        assert_eq!((r.name.as_str(), r.folder.as_str(), r.password.as_str()), ("a renamed", "Old place", "keep"), "keeps its place and its password");

        let m = merge(&existing, &[], &[], &set, &["From Luca".to_string()], &|_| Dup::Keep);
        assert_eq!(m.added, 2);
        assert_eq!(m.remotes[2].path(), vec!["From Luca".to_string(), "Acme".into(), "New".into()]);
        assert!(m.folders.contains(&"From Luca/Acme/New".to_string()));
    }
}
