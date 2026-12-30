//! "Remote" tab: machines reached directly (not through a hypervisor) by
//! integrated RDP, VNC or SSH. The tree is customer / folders / connection;
//! open sessions are tabs in the central area.

use crate::ui::theme::Bold as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use egui::{Color32, FontId, Key, Pos2, Rect, RichText, Stroke, Ui, Vec2};
use egui_winit::winit::keyboard::KeyCode;

use crate::config::{RemoteConnection, RemoteProtocol};
use crate::rdp::{RdpSession, RdpTarget};
use crate::ssh::{SshSession, SshTarget};
use crate::ui::tabs::console::{self as con, Live};
use crate::vnc::{VncSession, VncStatus, VncTarget};

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteAction {
    None,
    /// Add or replace (by id) a connection
    Save(RemoteConnection),
    Delete(String),
    /// New folders / connections moved (drag and drop, rename, new folder)
    Reorganize { remotes: Vec<RemoteConnection>, folders: Vec<String>, creds: Vec<RemoteConnection>, what: String },
    /// Logins of a folder (all protocols) replaced by these
    SaveFolderCreds { path: String, creds: Vec<RemoteConnection> },
    /// SSH in the terminal of this PC
    SystemSsh(Box<RemoteConnection>),
    /// A host offered a certificate / key not pinned yet
    TrustCert { key: String, fingerprint: String },
}

/// What an open session shows.
pub enum SessionKind {
    Screen(Live),
    /// Remote Desktop waiting for its first frame, to log on once with the right size
    Opening(Box<RemoteConnection>),
    Ssh(Arc<SshSession>),
    /// Could not even start (bad settings)
    Failed(String),
}

pub struct RemoteSession {
    pub conn_id: String,
    pub title: String,
    pub kind: SessionKind,
    texture: Option<egui::TextureHandle>,
    last_version: u64,
    pub(crate) focused: bool,
    pressed: HashSet<u32>,
    rdp_pending: Option<((u16, u16), f64)>,
    wheel_acc: f32,
    /// Set by the "Reconnect" button of the not-connected page.
    pub(crate) reconnect_req: bool,
    /// Shown in a window of its own
    detached: bool,
    /// Its window is fullscreen
    window_full: bool,
    /// Bring its window to the front
    raise: bool,
    /// The keyboard was here at the last frame (clipboard exchange with a VNC server)
    had_keys: bool,
}

impl RemoteSession {
    fn status(&self) -> VncStatus {
        match &self.kind {
            SessionKind::Screen(l) => l.status(),
            SessionKind::Opening(c) => VncStatus::Connecting { message: format!("Connecting to {} (RDP)...", c.host) },
            SessionKind::Ssh(s) => s.status(),
            SessionKind::Failed(e) => VncStatus::Disconnected { error: Some(e.clone()) },
        }
    }
    fn close(&self) {
        match &self.kind {
            SessionKind::Screen(Live::Rdp(r)) => r.disconnect(),
            SessionKind::Screen(Live::Vnc(v)) => v.disconnect(),
            SessionKind::Ssh(s) => s.disconnect(),
            SessionKind::Failed(_) | SessionKind::Opening(_) => {}
        }
    }
}

/// The connection editor window.
pub struct Editor {
    pub conn: RemoteConnection,
    pub is_new: bool,
    /// Tag being typed
    tags_text: String,
    port_text: String,
    show_secret: bool,
    error: Option<String>,
    /// Open the session once saved (asked from the VM console)
    connect: bool,
}

impl Editor {
    /// A VM to add to Remote: the window asks where it goes.
    pub fn for_vm(conn: RemoteConnection, connect: bool) -> Self {
        let mut ed = Self::new(conn, true);
        ed.connect = connect;
        ed
    }

    fn new(conn: RemoteConnection, is_new: bool) -> Self {
        Self {
            tags_text: String::new(),
            port_text: if conn.port == 0 { String::new() } else { conn.port.to_string() },
            conn,
            is_new,
            show_secret: false,
            error: None,
            connect: false,
        }
    }
}

#[derive(Default)]
pub struct RemoteState {
    /// Connection to open as soon as it is saved
    pub connect_after: Option<String>,
    /// Asked from the tree: ssh in the terminal of this PC
    system_ssh: Option<Box<RemoteConnection>>,
    pub selected: Option<String>,
    pub filter: String,
    /// Only the connections with all these tags
    pub tag_filter: Vec<String>,
    /// The tree shows only the connections whose port answers
    pub only_reachable: bool,
    /// Typed in the list of the tags, to find one
    tag_query: String,
    /// Tag being typed for the connection (its id) of the details or of the tree menu
    tag_text: (String, String),
    /// Tags changed from the tree
    tag_save: Option<RemoteConnection>,
    /// Open sessions, in tab order
    pub sessions: Vec<RemoteSession>,
    /// Session shown (connection id); None = details of the selected connection
    pub active: Option<String>,
    pub editor: Option<Editor>,
    pub confirm_delete: Option<String>,
    pub folder_dialog: Option<FolderDialog>,
    pub delete_folder: Option<Vec<String>>,
    /// The window shows only the active session
    pub fullscreen: bool,
    /// Folder logins (copy of the configuration, set by the app)
    pub creds: Vec<RemoteConnection>,
    pub cred_dialog: Option<CredDialog>,
    pub export_dialog: Option<ExportDialog>,
    pub import_dialog: Option<ImportDialog>,
    /// Reachability of the connections shown in the tree (connection id)
    reach: Arc<Mutex<HashMap<String, Reach>>>,
    /// Addresses of the host names, looked up when an IP is searched (host name)
    resolved: Arc<Mutex<HashMap<String, Resolved>>>,
}

/// DNS answer for a host name.
struct Resolved {
    at: std::time::Instant,
    /// The lookup is still running (`ips` = the previous answer)
    running: bool,
    ips: Vec<String>,
}

/// Seconds a DNS answer is kept, and lookups run at the same time
const RESOLVED_SECS: u64 = 300;
const RESOLVE_THREADS: usize = 8;

/// Last TCP check of a connection's port.
struct Reach {
    /// host:port checked (a new check when it changes)
    target: String,
    at: std::time::Instant,
    /// Last answer; None until the first one
    up: Option<bool>,
    /// A check runs now
    checking: bool,
}

/// Seconds before a machine is checked again (up / down)
const REACH_UP_SECS: u64 = 60;
const REACH_DOWN_SECS: u64 = 20;
/// Reachability checks running together
const REACH_THREADS: usize = 64;

/// "Export" window: a folder (or all) to an .ihcremote file.
pub struct ExportDialog {
    /// Folder exported (empty = the whole tree)
    scope: Vec<String>,
    with_creds: bool,
    keep_users: bool,
    pass1: String,
    pass2: String,
    error: Option<String>,
    done: Option<String>,
}

impl ExportDialog {
    fn new(scope: Vec<String>) -> Self {
        ExportDialog { scope, with_creds: false, keep_users: true, pass1: String::new(), pass2: String::new(), error: None, done: None }
    }
}

/// "Import" window: what was read, where it goes.
pub struct ImportDialog {
    source: String,
    /// Encrypted own-format file waiting for its passphrase (name, text)
    locked: Option<(String, String)>,
    pass: String,
    set: Option<crate::remote_io::ExportSet>,
    unsupported: usize,
    passwords_lost: bool,
    /// Folder that receives the import ("" = as in the file)
    under: String,
    /// Choice for every duplicate (None = not asked yet)
    dup_all: Option<crate::remote_io::Dup>,
    /// Per-connection choices (index in the import) that differ from it
    dup_one: HashMap<usize, crate::remote_io::Dup>,
    error: Option<String>,
}

impl ImportDialog {
    fn empty(under: &[String]) -> Self {
        ImportDialog {
            source: String::new(),
            locked: None,
            pass: String::new(),
            set: None,
            unsupported: 0,
            passwords_lost: false,
            under: under.iter().filter(|p| *p != NO_CUSTOMER).cloned().collect::<Vec<_>>().join("/"),
            dup_all: None,
            dup_one: HashMap::new(),
            error: None,
        }
    }

    /// Read the chosen files (several .remmina, or one file of another kind).
    fn load(&mut self, files: Vec<std::path::PathBuf>) {
        use crate::remote_io as io;
        let mut texts = Vec::new();
        for f in &files {
            match std::fs::read(f) {
                Ok(b) => texts.push((f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), String::from_utf8_lossy(&b).to_string())),
                Err(e) => {
                    self.error = Some(format!("{}: {}", f.display(), e));
                    return;
                }
            }
        }
        self.source = match texts.len() {
            0 => return,
            1 => texts[0].0.clone(),
            n => format!("{} files", n),
        };
        let mut set = io::ExportSet::default();
        for (name, text) in texts.iter() {
            match io::parse_any(name, text, None) {
                Ok(io::Parsed::Own(io::Read::Set(s))) => append(&mut set, s),
                Ok(io::Parsed::Own(io::Read::NeedPassphrase)) => {
                    if texts.len() > 1 {
                        self.error = Some(format!("{} is encrypted: import it on its own.", name));
                        return;
                    }
                    self.locked = Some((name.clone(), text.clone()));
                    return;
                }
                Ok(io::Parsed::Foreign(f)) => {
                    self.unsupported += f.unsupported;
                    self.passwords_lost |= f.passwords_lost;
                    append(&mut set, f.set);
                }
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            }
        }
        self.set = Some(set);
    }

    fn unlock(&mut self) {
        let Some((_, text)) = self.locked.clone() else { return };
        match crate::remote_io::read(&text, Some(&self.pass)) {
            Ok(crate::remote_io::Read::Set(s)) => {
                self.set = Some(s);
                self.locked = None;
                self.pass.clear();
                self.error = None;
            }
            Ok(crate::remote_io::Read::NeedPassphrase) => {}
            Err(e) => self.error = Some(e),
        }
    }
}

fn append(a: &mut crate::remote_io::ExportSet, b: crate::remote_io::ExportSet) {
    for f in b.folders {
        if !a.folders.contains(&f) {
            a.folders.push(f);
        }
    }
    a.connections.extend(b.connections);
    a.creds.extend(b.creds);
}

/// Remmina profiles of this user (Linux), if any.
fn remmina_files() -> Vec<std::path::PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return Vec::new() };
    let mut dirs = vec![home.join(".local/share/remmina"), home.join(".remmina")];
    if let Some(x) = std::env::var_os("XDG_DATA_HOME") {
        dirs.insert(0, std::path::PathBuf::from(x).join("remmina"));
    }
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            let v: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().map(|x| x == "remmina").unwrap_or(false)).collect();
            if !v.is_empty() {
                return v;
            }
        }
    }
    Vec::new()
}

fn pick_import_files() -> Option<Vec<std::path::PathBuf>> {
    rfd::FileDialog::new()
        .set_title("Import Remote connections")
        .add_filter("All supported", &[crate::remote_io::EXTENSION, "remmina", "rdm", "xml", "csv", "json"])
        .add_filter("inXpire Remote export", &[crate::remote_io::EXTENSION])
        .add_filter("Remmina profiles", &["remmina"])
        .add_filter("Remote Desktop Manager (.rdm / .xml / .csv)", &["rdm", "xml", "csv"])
        .add_filter("All files", &["*"])
        .pick_files()
}

/// "Credentials" window of a folder: one login per protocol.
pub struct CredDialog {
    path: Vec<String>,
    /// RDP, VNC, SSH (in RemoteProtocol::ALL order)
    logins: Vec<RemoteConnection>,
    show_secret: bool,
    /// "Apply to everything below" asked: waiting for the confirmation
    confirm_force: bool,
}

fn new_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("rm_{:x}", n)
}

fn icon(p: RemoteProtocol) -> &'static str {
    match p {
        RemoteProtocol::Rdp => "🖥",
        RemoteProtocol::Vnc => "🖵",
        RemoteProtocol::Ssh => "⌨",
    }
}

/// First of `ips` matching the IP searched.
fn matches_ip(ips: &[String], q: &str) -> Option<String> {
    let q = q.to_lowercase();
    ips.iter().find(|ip| crate::ui::tree::ip_matches(&q, ip)).cloned()
}

/// Tags in use and how many connections have each, by name; "SQL" and "sql" are the same tag.
fn all_tags(remotes: &[RemoteConnection]) -> Vec<(String, usize)> {
    let mut m = std::collections::BTreeMap::<String, (String, usize)>::new();
    for c in remotes {
        let mut seen = std::collections::HashSet::new();
        for t in c.tags.iter().filter(|t| seen.insert(t.to_lowercase())) {
            m.entry(t.to_lowercase()).or_insert_with(|| (t.clone(), 0)).1 += 1;
        }
    }
    m.into_values().collect()
}

fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase())
}

/// Add the tags typed in `text` (comma separated, "#" allowed), spelled as those already in use.
fn add_tags(tags: &mut Vec<String>, text: &str, all: &[(String, usize)]) -> bool {
    let before = tags.len();
    for t in text.split(',').map(|t| t.trim().trim_start_matches('#').trim()).filter(|t| !t.is_empty()) {
        if !has_tag(tags, t) {
            let known = all.iter().find(|(k, _)| k.to_lowercase() == t.to_lowercase()).map(|(k, _)| k.as_str());
            tags.push(known.unwrap_or(t).to_string());
        }
    }
    tags.len() != before
}

/// Add the tag, or remove it if there.
fn toggle_tag(tags: &mut Vec<String>, tag: &str) {
    if has_tag(tags, tag) {
        tags.retain(|t| t.to_lowercase() != tag.to_lowercase());
    } else {
        tags.push(tag.to_string());
    }
}

/// A tag with its "✖"; true when that is clicked.
fn tag_chip(ui: &mut Ui, tag: &str, tip: &str) -> bool {
    let text = format!(" 🏷 {} ", tag);
    // the tag and its "✖" stay on the same line
    let w = ui.fonts(|f| f.layout_no_wrap(text.clone(), egui::FontId::proportional(11.5), Color32::WHITE).size().x);
    if ui.available_size_before_wrap().x < w + 36.0 {
        ui.end_row();
    }
    ui.label(RichText::new(text).size(11.5).color(crate::ui::theme::rgb(0, 80, 160)).background_color(crate::ui::theme::rgb(225, 238, 252)));
    let r = crate::ui::close_x(ui, true).on_hover_text(tip).clicked();
    ui.add_space(4.0);
    r
}

/// Field to type a new tag, with the known ones that match; true when `tags` changed.
fn tag_field(ui: &mut Ui, tags: &mut Vec<String>, text: &mut String, all: &[(String, usize)]) -> bool {
    let r = ui.add(egui::TextEdit::singleline(text).hint_text("add a tag").desired_width(110.0));
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let add = ui.add_enabled(!text.trim().is_empty(), egui::Button::new("➕").small()).on_hover_text("Add the tag (several: separate them with commas)").clicked();
    let mut changed = false;
    if enter || add {
        changed = add_tags(tags, text, all);
        text.clear();
        r.request_focus(); // ready for another one
    }
    let q = text.trim().trim_start_matches('#').to_lowercase();
    if !q.is_empty() {
        for (t, _) in all.iter().filter(|(t, _)| t.to_lowercase().contains(&q) && !has_tag(tags, t)).take(5) {
            if ui.small_button(format!("#{}", t)).on_hover_text("Tag already in use: click to add it").clicked() {
                tags.push(t.clone());
                text.clear();
                changed = true;
                break;
            }
        }
    }
    changed
}

/// The tags of a connection, to remove or add; true when they changed.
fn tag_editor(ui: &mut Ui, tags: &mut Vec<String>, text: &mut String, all: &[(String, usize)]) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut remove = None;
        for t in tags.iter() {
            if tag_chip(ui, t, &format!("Remove tag '{}'", t)) {
                remove = Some(t.clone());
            }
        }
        if let Some(t) = &remove {
            tags.retain(|x| x != t);
        }
        let added = tag_field(ui, tags, text, all);
        let others: Vec<&String> = all.iter().map(|(t, _)| t).filter(|t| !has_tag(tags, t)).collect();
        let mut picked = None;
        if !others.is_empty() {
            ui.menu_button("🏷", |ui| {
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for t in others {
                        if ui.button(t).clicked() {
                            picked = Some(t.clone());
                            ui.close_menu();
                        }
                    }
                });
            })
            .response
            .on_hover_text("Choose among the tags already in use");
        }
        let chosen = picked.is_some();
        tags.extend(picked);
        remove.is_some() || added || chosen
    })
    .inner
}

/// List of the tags in use, to show only the connections that have those chosen.
fn tag_filter_menu(ui: &mut Ui, all: &[(String, usize)], st: &mut RemoteState) {
    ui.set_min_width(210.0);
    if all.is_empty() {
        ui.label("No tags yet: right click a connection to add one");
        return;
    }
    ui.add(egui::TextEdit::singleline(&mut st.tag_query).hint_text("🔍 Search tags").desired_width(200.0));
    let q = st.tag_query.trim().trim_start_matches('#').to_lowercase();
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        let mut none = true;
        for (t, n) in all.iter().filter(|(t, _)| t.to_lowercase().contains(&q)) {
            none = false;
            let mut on = has_tag(&st.tag_filter, t);
            if crate::ui::theme::checkbox(ui, &mut on, format!("{} ({})", t, n)).clicked() {
                toggle_tag(&mut st.tag_filter, t);
            }
        }
        if none {
            ui.label(RichText::new("No tag matches").italics().color(crate::ui::theme::map(Color32::GRAY)));
        }
    });
    if !st.tag_filter.is_empty() {
        ui.separator();
        if ui.button("Show all the connections").clicked() {
            st.tag_filter.clear();
            ui.close_menu();
        }
    }
}

/// `#text` searches only the tags.
fn matches(c: &RemoteConnection, q: &str) -> bool {
    let q = q.to_lowercase();
    if let Some(tag) = q.strip_prefix('#') {
        return c.tags.iter().any(|t| t.to_lowercase().contains(tag.trim()));
    }
    [&c.name, &c.host, &c.description, &c.customer, &c.folder, &c.username]
        .iter()
        .any(|s| s.to_lowercase().contains(&q))
        || c.tags.iter().any(|t| t.to_lowercase().contains(&q))
        || c.protocol.label().to_lowercase() == q
}

#[derive(Default)]
struct Node<'a> {
    children: BTreeMap<String, Node<'a>>,
    items: Vec<&'a RemoteConnection>,
}

impl<'a> Node<'a> {
    fn count(&self) -> usize {
        self.items.len() + self.children.values().map(|c| c.count()).sum::<usize>()
    }
}

impl RemoteState {
    /// Lightest possible reachability check: one TCP connection to the
    /// protocol port (3 s), in the background, repeated at most every
    /// minute. Some(true) = answers, Some(false) = not reachable, None = not
    /// known yet. While a check is repeated the last answer stays.
    fn reachable(&self, ctx: &egui::Context, c: &RemoteConnection) -> Option<bool> {
        let target = format!("{}:{}", c.host.trim(), c.port());
        let Ok(mut map) = self.reach.lock() else { return None };
        if let Some(r) = map.get(&c.id).filter(|r| r.target == target) {
            let max_age = if r.up == Some(true) { REACH_UP_SECS } else { REACH_DOWN_SECS };
            if r.checking || r.at.elapsed().as_secs() < max_age {
                return r.up;
            }
        }
        let last = map.get(&c.id).filter(|r| r.target == target).and_then(|r| r.up);
        let host = c.host.trim().to_string();
        if !crate::net::is_safe_host(&host) {
            map.insert(c.id.clone(), Reach { target, at: std::time::Instant::now(), up: Some(false), checking: false });
            return Some(false);
        }
        if map.values().filter(|r| r.checking).count() >= REACH_THREADS {
            return last; // its turn comes when one of the others ends
        }
        map.insert(c.id.clone(), Reach { target: target.clone(), at: std::time::Instant::now(), up: last, checking: true });
        let (reach, id, port, ctx) = (self.reach.clone(), c.id.clone(), c.port(), ctx.clone());
        std::thread::spawn(move || {
            let ok = crate::net::tcp_connect(&host, port, std::time::Duration::from_secs(3)).is_ok();
            if let Ok(mut m) = reach.lock() {
                m.insert(id, Reach { target, at: std::time::Instant::now(), up: Some(ok), checking: false });
            }
            ctx.request_repaint();
        });
        last
    }

    /// Look up, in the background, the host names not resolved yet (for the search by IP).
    /// Returns true while lookups are running.
    fn resolve_names(&self, ctx: &egui::Context, remotes: &[RemoteConnection]) -> bool {
        let Ok(mut map) = self.resolved.lock() else { return false };
        let mut todo: Vec<String> = Vec::new();
        for host in remotes.iter().map(|c| c.host.trim()) {
            if host.parse::<std::net::IpAddr>().is_ok() || !crate::net::is_safe_host(host) {
                continue;
            }
            if map.get(host).is_some_and(|r| r.running || r.at.elapsed().as_secs() < RESOLVED_SECS) {
                continue;
            }
            let ips = map.remove(host).map(|r| r.ips).unwrap_or_default();
            map.insert(host.to_string(), Resolved { at: std::time::Instant::now(), running: true, ips });
            todo.push(host.to_string());
        }
        let threads = todo.len().min(RESOLVE_THREADS);
        let queue = Arc::new(Mutex::new(todo));
        for _ in 0..threads {
            let (queue, resolved, ctx) = (queue.clone(), self.resolved.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let Some(host) = queue.lock().ok().and_then(|mut q| q.pop()) else { break };
                let ips = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 0u16))
                    .map(|a| a.map(|a| a.ip().to_string()).collect())
                    .unwrap_or_default();
                if let Ok(mut m) = resolved.lock() {
                    m.insert(host, Resolved { at: std::time::Instant::now(), running: false, ips });
                }
                ctx.request_repaint();
            });
        }
        map.values().any(|r| r.running)
    }

    /// Address of `c`'s host name matching the IP searched, if it is resolved.
    fn resolved_match(&self, c: &RemoteConnection, q: &str) -> Option<String> {
        let map = self.resolved.lock().ok()?;
        matches_ip(&map.get(c.host.trim())?.ips, q)
    }

    /// The session shown takes the keyboard: app shortcuts must not.
    pub fn captures_keyboard(&self) -> bool {
        self.active.as_ref().and_then(|id| self.sessions.iter().find(|s| &s.conn_id == id && !s.detached)).is_some_and(|s| s.focused && matches!(s.status(), VncStatus::Connected { .. }))
    }

    /// Open (or show) the session of a connection.
    pub fn connect(&mut self, c: &RemoteConnection) {
        self.selected = Some(c.id.clone());
        if let Some(s) = self.sessions.iter_mut().find(|s| s.conn_id == c.id) {
            if s.detached {
                s.raise = true;
            } else {
                self.active = Some(c.id.clone());
            }
            return;
        }
        let kind = open(c.with_inherited(&self.creds).0);
        self.sessions.push(RemoteSession {
            conn_id: c.id.clone(),
            title: c.title().to_string(),
            kind,
            texture: None,
            last_version: 0,
            focused: true,
            pressed: HashSet::new(),
            rdp_pending: None,
            wheel_acc: 0.0,
            reconnect_req: false,
            detached: false,
            window_full: false,
            raise: false,
            had_keys: false,
        });
        self.active = Some(c.id.clone());
    }

    fn last_docked(&self) -> Option<String> {
        self.sessions.iter().rev().find(|s| !s.detached).map(|s| s.conn_id.clone())
    }

    /// Move a session to a window of its own.
    pub fn detach(&mut self, id: &str) {
        let Some(s) = self.sessions.iter_mut().find(|s| s.conn_id == id) else { return };
        (s.detached, s.raise, s.window_full) = (true, true, false);
        if self.active.as_deref() == Some(id) {
            self.active = self.last_docked();
            self.fullscreen = false;
        }
    }

    /// Put a session back in the main window.
    pub fn dock(&mut self, id: &str) {
        let Some(s) = self.sessions.iter_mut().find(|s| s.conn_id == id) else { return };
        (s.detached, s.window_full) = (false, false);
        self.active = Some(id.to_string());
        self.selected = self.active.clone();
    }

    pub fn close(&mut self, id: &str) {
        if let Some(i) = self.sessions.iter().position(|s| s.conn_id == id) {
            self.sessions[i].close();
            self.sessions.remove(i);
        }
        if self.active.as_deref() == Some(id) {
            self.active = self.last_docked();
        }
        if self.active.is_none() {
            self.fullscreen = false;
        }
    }

    /// Sessions stopped on the certificate / host key `key`: open them again.
    pub fn retry_untrusted(&mut self, key: &str, remotes: &[RemoteConnection]) {
        let stuck: Vec<String> = self
            .sessions
            .iter()
            .filter(|s| matches!(s.status(), VncStatus::Disconnected { error: Some(e) } if crate::net::parse_untrusted(&e).is_some_and(|(k, _)| k == key)))
            .map(|s| s.conn_id.clone())
            .collect();
        for id in stuck {
            if let Some(c) = remotes.iter().find(|c| c.id == id) {
                self.reopen(c);
            }
        }
    }

    fn reopen(&mut self, c: &RemoteConnection) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.conn_id == c.id) {
            s.close();
            s.kind = open(c.with_inherited(&self.creds).0);
            s.title = c.title().to_string();
            s.texture = None;
            s.last_version = 0;
            s.rdp_pending = None;
        }
    }
}

/// Remote Desktop starts when its area is drawn (a wrong size would need a second logon); the others now.
fn open(c: RemoteConnection) -> SessionKind {
    match c.protocol {
        RemoteProtocol::Rdp => SessionKind::Opening(Box::new(c)),
        _ => start(&c, (0, 0)),
    }
}

/// `size`: desktop size of a Remote Desktop session.
fn start(c: &RemoteConnection, size: (u16, u16)) -> SessionKind {
    let host = c.host.trim().to_string();
    if !crate::net::is_safe_host(&host) {
        return SessionKind::Failed(format!("Invalid host name or address: '{}'", host));
    }
    match c.protocol {
        RemoteProtocol::Rdp => match RdpSession::new(RdpTarget {
            host,
            port: c.port(),
            username: c.username.clone(),
            password: c.password.clone(),
            domain: c.domain.clone(),
            width: size.0,
            height: size.1,
        }) {
            Ok(s) => SessionKind::Screen(Live::Rdp(Arc::new(s))),
            Err(e) => SessionKind::Failed(e),
        },
        RemoteProtocol::Vnc => SessionKind::Screen(Live::Vnc(Arc::new(VncSession::new_target(
            c.id.clone(),
            VncTarget::Direct { host, port: c.port(), password: c.password.clone() },
        )))),
        RemoteProtocol::Ssh => match SshSession::new(SshTarget {
            host,
            port: c.port(),
            username: c.username.clone(),
            password: c.password.clone(),
            private_key: c.private_key.clone(),
            key_passphrase: c.key_passphrase.clone(),
            cols: 120,
            rows: 36,
        }) {
            Ok(s) => SessionKind::Ssh(Arc::new(s)),
            Err(e) => SessionKind::Failed(e),
        },
    }
}

// =============================================================================
// Left panel: the tree
// =============================================================================

/// Tree node of the customer that holds connections without one
pub const NO_CUSTOMER: &str = "(no customer)";

/// What is being dragged in the Remote tree.
#[derive(Clone, Debug, PartialEq)]
enum DragItem {
    Conn(String),
    Folder(Vec<String>),
}

/// New sub-folder / rename window.
pub struct FolderDialog {
    /// Folder that gets the new one (empty = a new customer)
    parent: Vec<String>,
    /// Some: rename this folder instead
    rename: Option<Vec<String>>,
    name: String,
    error: Option<String>,
}

fn split_folder(f: &str) -> Vec<String> {
    f.split('/').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// How many folders there are under `path`.
fn subfolders(remotes: &[RemoteConnection], folders: &[String], path: &[String]) -> usize {
    let mut all: HashSet<Vec<String>> = HashSet::new();
    for p in remotes.iter().map(|c| c.path()).chain(folders.iter().map(|f| split_folder(f))).filter(|p| p.starts_with(path)) {
        all.extend((path.len() + 1..=p.len()).map(|n| p[..n].to_vec()));
    }
    all.len()
}

/// Delete the folder `path` with its connections, sub-folders and logins. The folder
/// that held it stays, also when nothing is left in it.
fn without_folder(remotes: &[RemoteConnection], folders: &[String], creds: &[RemoteConnection], path: &[String]) -> RemoteAction {
    let rs: Vec<RemoteConnection> = remotes.iter().filter(|c| !c.path().starts_with(path)).cloned().collect();
    let mut fs: Vec<String> = folders.iter().filter(|f| !split_folder(f).starts_with(path)).cloned().collect();
    let parent = path[..path.len().saturating_sub(1)].join("/");
    if path.len() > 1 && path[0] != NO_CUSTOMER && !fs.contains(&parent) {
        fs.push(parent);
    }
    let n = remotes.len() - rs.len();
    RemoteAction::Reorganize {
        remotes: rs,
        folders: fs,
        creds: creds.iter().filter(|c| !split_folder(&c.folder).starts_with(path)).cloned().collect(),
        what: if n == 0 { format!("Folder '{}' deleted", path.join(" / ")) } else { format!("Folder '{}' deleted with its {} connections", path.join(" / "), n) },
    }
}

/// Put a connection in the folder `path` (customer first).
fn place(c: &mut RemoteConnection, path: &[String]) {
    c.customer = match path.first() {
        Some(p) if p != NO_CUSTOMER => p.clone(),
        _ => String::new(),
    };
    c.folder = path.iter().skip(1).cloned().collect::<Vec<_>>().join("/");
}

/// Move the folder `from` (and all it holds) to the path `to`.
pub(crate) fn relocate(remotes: &[RemoteConnection], folders: &[String], creds: &[RemoteConnection], from: &[String], to: &[String]) -> (Vec<RemoteConnection>, Vec<String>, Vec<RemoteConnection>) {
    let mut cs = creds.to_vec();
    for c in cs.iter_mut() {
        let p = split_folder(&c.folder);
        if p.starts_with(from) {
            let mut np = to.to_vec();
            np.extend(p[from.len()..].iter().cloned());
            c.folder = np.join("/");
            c.id = RemoteConnection::cred_id(&c.folder, c.protocol);
        }
    }
    let mut rs = remotes.to_vec();
    for c in rs.iter_mut() {
        let p = c.path();
        if p.starts_with(from) {
            let mut np = to.to_vec();
            np.extend(p[from.len()..].iter().cloned());
            place(c, &np);
        }
    }
    let mut fs: Vec<String> = Vec::new();
    for f in folders {
        let p = split_folder(f);
        let np = if p.starts_with(from) {
            let mut np = to.to_vec();
            np.extend(p[from.len()..].iter().cloned());
            np
        } else {
            p
        };
        let s = np.join("/");
        if !s.is_empty() && !fs.contains(&s) {
            fs.push(s);
        }
    }
    let s = to.join("/");
    if !s.is_empty() && !fs.contains(&s) {
        fs.push(s);
    }
    (rs, fs, cs)
}

pub fn render_tree(ui: &mut Ui, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState) -> RemoteAction {
    let mut action = RemoteAction::None;
    let mut count_at = None;
    let tags = all_tags(remotes);
    // a tag no connection has any more would hide everything
    st.tag_filter.retain(|f| tags.iter().any(|(t, _)| t.to_lowercase() == f.to_lowercase()));
    ui.horizontal(|ui| {
        // Buttons first, then the field takes what is left: a row wider than the
        // panel makes the resizable panel grow at every frame.
        if ui.button("➕").on_hover_text("New connection").clicked() {
            let mut c = RemoteConnection { id: new_id(), ..Default::default() };
            // Start in the customer of the selected connection
            if let Some(sel) = st.selected.as_ref().and_then(|id| remotes.iter().find(|r| &r.id == id)) {
                c.customer = sel.customer.clone();
                c.folder = sel.folder.clone();
            }
            st.editor = Some(Editor::new(c, true));
        }
        if ui.button("📁").on_hover_text("New customer folder").clicked() {
            st.folder_dialog = Some(FolderDialog { parent: Vec::new(), rename: None, name: String::new(), error: None });
        }
        ui.menu_button("⬍", |ui| {
            if ui.button("📤 Export all...").on_hover_text("Save the whole tree to a file for a colleague, with or without credentials").clicked() {
                st.export_dialog = Some(ExportDialog::new(Vec::new()));
                ui.close_menu();
            }
            if ui.button("📥 Import from file...").on_hover_text("inXpire Remote export, Remmina profiles, Devolutions Remote Desktop Manager .rdm / .csv, mRemoteNG .csv").clicked() {
                ui.close_menu();
                if let Some(files) = pick_import_files() {
                    let mut d = ImportDialog::empty(&[]);
                    d.load(files);
                    st.import_dialog = Some(d);
                }
            }
            let rem = remmina_files();
            if !rem.is_empty() && ui.button(format!("📥 Import from Remmina on this PC ({})", rem.len())).clicked() {
                let mut d = ImportDialog::empty(&[]);
                d.load(rem);
                st.import_dialog = Some(d);
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("Export / import");
        let n = st.tag_filter.len();
        ui.menu_button(if n == 0 { "🏷".to_string() } else { format!("🏷 {}", n) }, |ui| tag_filter_menu(ui, &tags, st)).response.on_hover_text("Search by tag");
        // the field, then the clear button (22 pt)
        let w = (ui.available_width() - 24.0 - ui.spacing().item_spacing.x).max(40.0);
        let r = ui.add_sized([w, 20.0], egui::TextEdit::singleline(&mut st.filter).hint_text("🔍 Search name, IP, host, customer, tag…").desired_width(w));
        if r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            st.filter.clear();
        }
        if crate::ui::close_x(ui, !st.filter.is_empty()).on_hover_text("Clear the search").clicked() {
            st.filter.clear();
        }
    });
    if !st.tag_filter.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for t in st.tag_filter.clone() {
                if tag_chip(ui, &t, "Remove from the search") {
                    toggle_tag(&mut st.tag_filter, &t);
                }
            }
        });
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        crate::ui::theme::checkbox(ui, &mut st.only_reachable, RichText::new("Reachable only").small())
            .on_hover_text("Show only the machines whose port answers now. Checked again every minute");
        count_at = Some(ui.label(" ").rect.left_center());
    });
    ui.separator();

    let q = st.filter.trim().to_string();
    let searching = !q.is_empty() || !st.tag_filter.is_empty();
    let mut root = Node::default();
    if !searching && !st.only_reachable {
        for f in folders {
            let mut n = &mut root;
            for part in split_folder(f) {
                n = n.children.entry(part).or_default();
            }
        }
    }
    // An IP is searched: host names count too, through DNS
    let by_ip = crate::ui::tree::looks_like_ip(&q.to_lowercase());
    if by_ip && st.resolve_names(ui.ctx(), remotes) {
        ui.label(RichText::new("Looking up host names…").small().italics().color(crate::ui::theme::map(Color32::GRAY)));
    }
    let (mut found, mut asked, mut unknown) = (0, 0, 0);
    for c in remotes.iter().filter(|c| st.tag_filter.iter().all(|t| has_tag(&c.tags, t))).filter(|c| q.is_empty() || matches(c, &q) || (by_ip && st.resolved_match(c, &q).is_some())) {
        if st.only_reachable {
            asked += 1;
            match st.reachable(ui.ctx(), c) {
                Some(true) => {}
                Some(false) => continue,
                None => {
                    unknown += 1;
                    continue;
                }
            }
        }
        found += 1;
        let mut n = &mut root;
        for part in c.path() {
            n = n.children.entry(part).or_default();
        }
        n.items.push(c);
    }
    let count = if !st.only_reachable {
        format!("{} connections · drag to move", remotes.len())
    } else if unknown > 0 {
        format!("{} of {} · checking {}…", found, asked, unknown)
    } else {
        format!("{} of {} answer", found, asked)
    };
    if let Some(at) = count_at {
        ui.painter().text(at, egui::Align2::LEFT_CENTER, count, egui::TextStyle::Small.resolve(ui.style()), crate::ui::theme::map(Color32::GRAY));
    }
    if st.only_reachable {
        // the checks go on also when nothing else redraws the window
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(10));
    }
    if (searching || st.only_reachable) && found == 0 && !remotes.is_empty() {
        let what = if asked > 0 {
            if unknown > 0 { "Checking which machines answer…".to_string() } else { "None of these machines answers now".to_string() }
        } else if q.is_empty() { "No connection has all these tags".to_string() } else { format!("No connection matches \"{}\"{}", q, if st.tag_filter.is_empty() { "" } else { " with these tags" }) };
        ui.label(RichText::new(what).italics().color(crate::ui::theme::map(Color32::GRAY)));
    }
    if remotes.is_empty() && folders.is_empty() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("No remote connections yet").color(crate::ui::theme::map(Color32::GRAY)));
            ui.add_space(6.0);
            if ui.button("➕ New connection...").clicked() {
                st.editor = Some(Editor::new(RemoteConnection { id: new_id(), ..Default::default() }, true));
            }
        });
    } else {
        let mut drop: Option<(DragItem, Vec<String>)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            draw_node(ui, &root, &mut Vec::new(), st, searching, &tags, &mut drop);
        });
        // While dragging: what is moving, next to the pointer
        if let Some(p) = egui::DragAndDrop::payload::<DragItem>(ui.ctx()) {
            let what = match &*p {
                DragItem::Conn(id) => remotes.iter().find(|r| &r.id == id).map(|r| format!("🖥 {}", r.title())).unwrap_or_default(),
                DragItem::Folder(f) => format!("📁 {}", f.last().cloned().unwrap_or_default()),
            };
            if let Some(pos) = ui.ctx().pointer_hover_pos() {
                egui::Area::new(egui::Id::new("remote_drag_label"))
                    .fixed_pos(pos + Vec2::new(14.0, 10.0))
                    .order(egui::Order::Tooltip)
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(what));
                    });
            }
        }
        if let Some((item, target)) = drop {
            action = move_item(remotes, folders, &st.creds, item, &target);
        }
    }
    folder_window(ui.ctx(), remotes, folders, st, &mut action);
    cred_window(ui.ctx(), remotes, folders, st, &mut action);
    export_window(ui.ctx(), remotes, folders, st);
    import_window(ui.ctx(), remotes, folders, st, &mut action);
    if let Some(c) = st.system_ssh.take() {
        action = RemoteAction::SystemSsh(c);
    }
    if let Some(c) = st.tag_save.take() {
        action = RemoteAction::Save(c);
    }
    action
}

fn export_window(ctx: &egui::Context, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState) {
    use crate::remote_io as io;
    let creds = st.creds.clone();
    let Some(d) = st.export_dialog.as_mut() else { return };
    let mut open = true;
    let mut close = false;
    let what = if d.scope.is_empty() { "all connections".to_string() } else { d.scope.join(" / ") };
    egui::Window::new(format!("📤 Export {}", what)).open(&mut open).collapsible(false).resizable(false).default_width(440.0).show(ctx, |ui| {
        let set = io::select(remotes, folders, &creds, &d.scope);
        ui.label(format!("{} connection(s), {} folder(s), {} folder login(s).", set.connections.len(), set.folders.len(), set.creds.len()));
        ui.add_space(6.0);
        crate::ui::theme::checkbox(ui, &mut d.with_creds, "Include credentials (passwords, SSH keys and passphrases)");
        if d.with_creds {
            ui.label(RichText::new("The file is encrypted with this passphrase. Give it to your colleague by another channel (phone, not in the same e-mail).").small().color(crate::ui::theme::map(Color32::GRAY)));
            egui::Grid::new("exp_pass").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                ui.label("Passphrase");
                ui.add(egui::TextEdit::singleline(&mut d.pass1).password(true).desired_width(220.0));
                ui.end_row();
                ui.label("Repeat");
                ui.add(egui::TextEdit::singleline(&mut d.pass2).password(true).desired_width(220.0));
                ui.end_row();
            });
        } else {
            crate::ui::theme::checkbox(ui, &mut d.keep_users, "Keep user names and domains");
            ui.label(RichText::new("Passwords, SSH keys and passphrases are left out: the file is plain JSON.").small().color(crate::ui::theme::map(Color32::GRAY)));
        }
        if let Some(e) = &d.error {
            ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40)));
        }
        if let Some(m) = &d.done {
            ui.label(RichText::new(m).color(crate::ui::theme::rgb(20, 140, 60)));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(!set.connections.is_empty() || !set.folders.is_empty(), egui::Button::new("💾 Save to file...")).clicked() {
                let mut set = set.clone();
                let pass = if d.with_creds {
                    if d.pass1 != d.pass2 {
                        d.error = Some("The two passphrases differ.".into());
                        return;
                    }
                    Some(d.pass1.clone())
                } else {
                    io::strip_secrets(&mut set);
                    if !d.keep_users {
                        for c in set.connections.iter_mut() {
                            c.username.clear();
                            c.domain.clear();
                        }
                        set.creds.clear();
                    }
                    None
                };
                match io::write(&set, pass.as_deref()) {
                    Err(e) => d.error = Some(e),
                    Ok(text) => {
                        let base = d.scope.last().cloned().unwrap_or_else(|| "remote".into()).replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "_");
                        let file = rfd::FileDialog::new()
                            .set_title("Save Remote connections")
                            .set_file_name(format!("{}-connections.{}", base, io::EXTENSION))
                            .add_filter("inXpire Remote export", &[io::EXTENSION])
                            .save_file();
                        if let Some(p) = file {
                            match std::fs::write(&p, text) {
                                Ok(_) => {
                                    d.error = None;
                                    d.pass1.clear();
                                    d.pass2.clear();
                                    d.done = Some(format!("Saved {} connection(s) to {}{}", set.connections.len(), p.display(), if pass.is_some() { " (encrypted)" } else { "" }));
                                }
                                Err(e) => d.error = Some(format!("{}: {}", p.display(), e)),
                            }
                        }
                    }
                }
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    });
    if !open || close {
        st.export_dialog = None;
    }
}

fn import_window(ctx: &egui::Context, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState, action: &mut RemoteAction) {
    use crate::remote_io as io;
    let creds = st.creds.clone();
    let Some(d) = st.import_dialog.as_mut() else { return };
    let mut open = true;
    let mut close = false;
    egui::Window::new(format!("📥 Import {}", d.source)).open(&mut open).collapsible(false).default_width(560.0).show(ctx, |ui| {
        if let Some(e) = &d.error {
            ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40)));
        }
        if d.locked.is_some() {
            ui.label("The file is encrypted: it holds credentials. Enter the passphrase chosen at export.");
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut d.pass).password(true).desired_width(240.0));
                if ui.button("🔓 Open").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    d.unlock();
                }
            });
            if ui.button("Cancel").clicked() {
                close = true;
            }
            return;
        }
        let Some(set) = d.set.as_ref() else {
            if ui.button("Close").clicked() {
                close = true;
            }
            return;
        };
        ui.label(format!("{} connection(s), {} folder(s), {} folder login(s).", set.connections.len(), set.folders.len(), set.creds.len()));
        if d.unsupported > 0 {
            ui.label(RichText::new(format!("{} entr(ies) of other kinds (web, SPICE, ...) left out.", d.unsupported)).small().color(crate::ui::theme::map(Color32::GRAY)));
        }
        if d.passwords_lost {
            ui.label(RichText::new("⚠ The passwords are encrypted by the other tool and are not imported: set them afterwards, or give logins to the folders.").color(crate::ui::theme::rgb(190, 110, 0)));
        }
        if set.has_secrets() {
            ui.label(RichText::new("🔑 Credentials included: they are stored encrypted on this PC.").small());
        }
        ui.add_space(4.0);
        egui::Grid::new("imp_opts").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label("Put under folder");
            ui.add(egui::TextEdit::singleline(&mut d.under).hint_text("as in the file (e.g. From Luca/Acme)").desired_width(300.0));
            ui.end_row();
        });
        let under: Vec<String> = split_folder(&d.under);
        let dups = io::duplicates(remotes, set);
        let ndup = dups.iter().filter(|x| x.is_some()).count();
        if ndup > 0 {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).fill(crate::ui::theme::rgb(255, 246, 225)).show(ui, |ui| {
                ui.label(RichText::new(format!("⚠ {} connection(s) already in the tree (same protocol, host and port). What should be done with them?", ndup)).bold().color(crate::ui::theme::rgb(150, 90, 0)));
                ui.horizontal(|ui| {
                    for (v, l, tip) in [
                        (io::Dup::Skip, "Skip", "Leave the existing ones as they are"),
                        (io::Dup::Replace, "Replace", "Update the existing ones with the file; they keep their folder, and logins empty in the file are kept"),
                        (io::Dup::Keep, "Keep both", "Add them as new connections"),
                    ] {
                        if ui.radio(d.dup_all == Some(v), l).on_hover_text(tip).clicked() {
                            d.dup_all = Some(v);
                            d.dup_one.clear();
                        }
                    }
                });
                egui::CollapsingHeader::new(format!("Choose one by one ({})", ndup)).id_salt("imp_dups").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        egui::Grid::new("imp_dup_grid").num_columns(3).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
                            for (i, e) in dups.iter().enumerate() {
                                let Some(e) = e else { continue };
                                let c = &set.connections[i];
                                let ex = &remotes[*e];
                                ui.label(format!("{} {}  ({}:{})", icon(c.protocol), c.title(), c.host, c.port()));
                                ui.label(RichText::new(format!("exists as {}", ex.path_label())).small().color(crate::ui::theme::map(Color32::GRAY)));
                                let cur = d.dup_one.get(&i).copied().or(d.dup_all);
                                let txt = match cur {
                                    Some(io::Dup::Skip) => "Skip",
                                    Some(io::Dup::Replace) => "Replace",
                                    Some(io::Dup::Keep) => "Keep both",
                                    None => "— choose —",
                                };
                                egui::ComboBox::from_id_salt(("imp_dup", i)).selected_text(txt).width(100.0).show_ui(ui, |ui| {
                                    for (v, l) in [(io::Dup::Skip, "Skip"), (io::Dup::Replace, "Replace"), (io::Dup::Keep, "Keep both")] {
                                        if ui.selectable_label(cur == Some(v), l).clicked() {
                                            d.dup_one.insert(i, v);
                                        }
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    });
                });
            });
        }
        let undecided = dups.iter().enumerate().filter(|(i, e)| e.is_some() && !d.dup_one.contains_key(i) && d.dup_all.is_none()).count();
        let (dall, done) = (d.dup_all, d.dup_one.clone());
        let m = io::merge(remotes, folders, &creds, set, &under, &|i| done.get(&i).copied().or(dall).unwrap_or(io::Dup::Skip));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("imp_preview").num_columns(3).striped(true).spacing([12.0, 2.0]).show(ui, |ui| {
                for c in m.remotes.iter().skip(remotes.len()).take(300) {
                    ui.label(format!("{} {}", icon(c.protocol), c.title()));
                    ui.label(format!("{}:{}", c.host, c.port()));
                    ui.label(RichText::new(c.path().join(" / ")).color(crate::ui::theme::map(Color32::GRAY)));
                    ui.end_row();
                }
            });
        });
        ui.separator();
        ui.horizontal(|ui| {
            let mut parts = vec![format!("{} new", m.added)];
            if m.replaced > 0 {
                parts.push(format!("{} replaced", m.replaced));
            }
            if m.skipped > 0 {
                parts.push(format!("{} skipped", m.skipped));
            }
            let summary = parts.join(", ");
            let any = m.added > 0 || m.replaced > 0 || m.folders.len() > folders.len();
            let btn = ui.add_enabled(undecided == 0 && any, egui::Button::new(RichText::new(format!("📥 Import ({})", summary)).bold()));
            if undecided > 0 {
                ui.label(RichText::new(format!("Choose what to do with {} duplicate(s)", undecided)).color(crate::ui::theme::rgb(150, 90, 0)));
            }
            if btn.clicked() {
                *action = RemoteAction::Reorganize {
                    what: format!("Imported from {}: {}", d.source, summary),
                    remotes: m.remotes,
                    folders: m.folders,
                    creds: m.creds,
                };
                close = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    });
    if !open || close {
        st.import_dialog = None;
    }
}

/// Folder "Credentials" window.
/// Folder logins `logins` (one per protocol) set on `path`, forced on
/// everything below it: for each protocol that has a login, the connections
/// under the folder lose their own login and the sub-folders theirs, so all of
/// them use the folder's. Returns (connections, folder logins, connections
/// changed, sub-folder logins removed).
pub(crate) fn force_down(remotes: &[RemoteConnection], creds: &[RemoteConnection], path: &[String], logins: &[RemoteConnection]) -> (Vec<RemoteConnection>, Vec<RemoteConnection>, usize, usize) {
    let protos: Vec<RemoteProtocol> = logins.iter().filter(|l| !l.has_no_login()).map(|l| l.protocol).collect();
    let mut rs = remotes.to_vec();
    let mut changed = 0;
    for c in rs.iter_mut().filter(|c| protos.contains(&c.protocol) && c.path().starts_with(path)) {
        if !c.has_no_login() || !c.domain.is_empty() {
            changed += 1;
        }
        c.username.clear();
        c.password.clear();
        c.domain.clear();
        c.private_key.clear();
        c.key_passphrase.clear();
    }
    let me = path.join("/");
    let before = creds.len();
    let mut cs: Vec<RemoteConnection> = creds.iter().filter(|c| c.folder != me && !(protos.contains(&c.protocol) && split_folder(&c.folder).starts_with(path))).cloned().collect();
    let removed = before - cs.len() - creds.iter().filter(|c| c.folder == me).count();
    cs.extend(logins.iter().filter(|l| !l.has_no_login()).cloned());
    (rs, cs, changed, removed)
}

fn cred_window(ctx: &egui::Context, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState, action: &mut RemoteAction) {
    let creds = st.creds.clone();
    let Some(d) = st.cred_dialog.as_mut() else { return };
    let mut open = true;
    let (mut save, mut cancel, mut force) = (false, false, false);
    egui::Window::new(format!("🔑 Credentials of {}", d.path.join(" / ")))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new("Used by every connection under this folder (sub-folders included) that has no login of its own. A sub-folder with its own credentials overrides these.").color(crate::ui::theme::map(Color32::GRAY)));
            ui.add_space(6.0);
            let show = d.show_secret;
            for l in d.logins.iter_mut() {
                ui.group(|ui| {
                    ui.label(RichText::new(format!("{} {}", icon(l.protocol), l.protocol.label())).bold());
                    egui::Grid::new(("cred_grid", l.protocol.label())).num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                        if l.protocol != RemoteProtocol::Vnc {
                            ui.label("User name:");
                            ui.add(egui::TextEdit::singleline(&mut l.username).desired_width(260.0));
                            ui.end_row();
                        }
                        ui.label("Password:");
                        ui.add(egui::TextEdit::singleline(&mut l.password).password(!show).desired_width(260.0));
                        ui.end_row();
                        if l.protocol == RemoteProtocol::Rdp {
                            ui.label("Domain:");
                            ui.add(egui::TextEdit::singleline(&mut l.domain).hint_text("optional").desired_width(260.0));
                            ui.end_row();
                        }
                        if l.protocol == RemoteProtocol::Ssh {
                            ui.label("Private key:");
                            ui.horizontal(|ui| {
                                ui.label(if l.private_key.is_empty() { "none" } else { "key saved" });
                                if ui.button("📂 Load key file...").clicked() {
                                    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
                                    let mut dlg = rfd::FileDialog::new().set_title("Choose the SSH private key");
                                    if let Some(dir) = home.map(|h| h.join(".ssh")).filter(|d| d.is_dir()) {
                                        dlg = dlg.set_directory(dir);
                                    }
                                    if let Some(k) = dlg.pick_file().and_then(|p| std::fs::read_to_string(p).ok()).filter(|k| k.contains("PRIVATE KEY") || k.trim_start().starts_with("PuTTY-User-Key-File-")) {
                                        l.private_key = k;
                                    }
                                }
                                if !l.private_key.is_empty() && ui.button("Remove").clicked() {
                                    l.private_key.clear();
                                    l.key_passphrase.clear();
                                }
                            });
                            ui.end_row();
                            if !l.private_key.is_empty() {
                                ui.label("Key passphrase:");
                                ui.add(egui::TextEdit::singleline(&mut l.key_passphrase).password(!show).desired_width(260.0));
                                ui.end_row();
                            }
                        }
                    });
                    if !l.has_no_login() || !l.domain.is_empty() {
                        if ui.small_button("Clear").clicked() {
                            let (id, folder, protocol) = (l.id.clone(), l.folder.clone(), l.protocol);
                            *l = RemoteConnection { id, folder, protocol, ..Default::default() };
                        }
                    }
                });
            }
            crate::ui::theme::checkbox(ui, &mut d.show_secret, "Show passwords");
            ui.add_space(4.0);
            let any = d.logins.iter().any(|l| !l.has_no_login());
            if d.confirm_force {
                let (_, _, n, m) = force_down(remotes, &creds, &d.path, &d.logins);
                let protos: Vec<&str> = d.logins.iter().filter(|l| !l.has_no_login()).map(|l| l.protocol.label()).collect();
                ui.label(
                    RichText::new(format!(
                        "⚠ {} connection(s) and {} sub-folder(s) below will lose their own {} login and use these.",
                        n,
                        m,
                        protos.join(" / ")
                    ))
                    .bold()
                    .color(crate::ui::theme::rgb(190, 60, 20)),
                );
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Confirm: overwrite below").bold().color(crate::ui::theme::rgb(190, 60, 20))).clicked() {
                        force = true;
                    }
                    if ui.button("Back").clicked() {
                        d.confirm_force = false;
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("💾 Save").bold()).clicked() {
                        save = true;
                    }
                    if ui
                        .add_enabled(any, egui::Button::new("⬇ Save and apply to everything below"))
                        .on_hover_text("The connections and sub-folders under this folder lose their own login for these protocols, so they all use this one")
                        .clicked()
                    {
                        d.confirm_force = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            }
        });
    if force {
        let (rs, cs, n, m) = force_down(remotes, &creds, &d.path, &d.logins);
        *action = RemoteAction::Reorganize {
            remotes: rs,
            folders: folders.to_vec(),
            creds: cs,
            what: format!("Credentials of '{}' applied to everything below ({} connection(s), {} sub-folder(s) reset)", d.path.join(" / "), n, m),
        };
        st.cred_dialog = None;
    } else if save {
        let creds = d.logins.iter().filter(|l| !l.has_no_login()).cloned().collect();
        *action = RemoteAction::SaveFolderCreds { path: d.path.join("/"), creds };
        st.cred_dialog = None;
    } else if cancel || !open {
        st.cred_dialog = None;
    }
}

/// Drop `item` on the folder `target`.
fn move_item(remotes: &[RemoteConnection], folders: &[String], creds: &[RemoteConnection], item: DragItem, target: &[String]) -> RemoteAction {
    match item {
        DragItem::Conn(id) => {
            let mut rs = remotes.to_vec();
            let Some(c) = rs.iter_mut().find(|c| c.id == id) else { return RemoteAction::None };
            if c.path() == target {
                return RemoteAction::None;
            }
            place(c, target);
            let what = format!("'{}' moved to {}", c.title(), target.join(" / "));
            RemoteAction::Reorganize { remotes: rs, folders: folders.to_vec(), creds: creds.to_vec(), what }
        }
        DragItem::Folder(src) => {
            if target.starts_with(&src) {
                return RemoteAction::None; // into itself or its own sub-folder
            }
            let Some(name) = src.last().cloned() else { return RemoteAction::None };
            let mut to = target.to_vec();
            to.push(name);
            if to == src {
                return RemoteAction::None;
            }
            let (rs, fs, cs) = relocate(remotes, folders, creds, &src, &to);
            RemoteAction::Reorganize { remotes: rs, folders: fs, creds: cs, what: format!("Folder '{}' moved to {}", src.join(" / "), to.join(" / ")) }
        }
    }
}

fn draw_node(ui: &mut Ui, node: &Node, path: &mut Vec<String>, st: &mut RemoteState, searching: bool, tags: &[(String, usize)], drop: &mut Option<(DragItem, Vec<String>)>) {
    for (name, child) in &node.children {
        path.push(name.clone());
        let id = egui::Id::new(("remote_folder", path.join("/")));
        let icon = if path.len() == 1 { "🏢" } else { "📁" };
        let joined = path.join("/");
        let key = if st.creds.iter().any(|c| c.folder == joined) { "  🔑" } else { "" };
        let mut header = egui::CollapsingHeader::new(RichText::new(format!("{} {}  ({}){}", icon, name, child.count(), key)).color(crate::ui::theme::rgb(30, 40, 55)))
            .id_salt(id)
            .default_open(path.len() == 1);
        if searching {
            header = header.open(Some(true));
        }
        let resp = header.show(ui, |ui| draw_node(ui, child, path, st, searching, tags, drop));
        let hr = resp.header_response;
        let here = path.clone();

        // The header row: a click opens / closes the folder, a drag moves it
        // (not the "no customer" one), right click shows the menu.
        let row = ui.interact(hr.rect, id.with("row"), egui::Sense::click_and_drag());
        if row.clicked() && !searching {
            let mut cs = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), hr.id, path.len() == 1);
            cs.toggle(ui);
            cs.store(ui.ctx());
        }
        if row.drag_started() && (here[0] != NO_CUSTOMER || here.len() > 1) {
            egui::DragAndDrop::set_payload(ui.ctx(), DragItem::Folder(here.clone()));
        }
        // ... and takes drops
        if let Some(p) = row.dnd_hover_payload::<DragItem>() {
            let ok = !matches!(&*p, DragItem::Folder(src) if here.starts_with(src));
            let col = if ok { crate::ui::theme::rgb(0, 120, 215) } else { crate::ui::theme::rgb(200, 60, 60) };
            ui.painter().rect_stroke(hr.rect.expand(1.0), 3.0, Stroke::new(1.5_f32, col));
        }
        if let Some(p) = row.dnd_release_payload::<DragItem>() {
            *drop = Some(((*p).clone(), here.clone()));
        }
        row.context_menu(|ui| {
            if ui.button("➕ New connection here...").clicked() {
                let mut c = RemoteConnection { id: new_id(), ..Default::default() };
                place(&mut c, &here);
                st.editor = Some(Editor::new(c, true));
                ui.close_menu();
            }
            if ui.button("🔑 Credentials...").on_hover_text("Login used by the connections under this folder that have none of their own").clicked() {
                let p = here.join("/");
                let logins = RemoteProtocol::ALL
                    .iter()
                    .map(|&proto| {
                        st.creds.iter().find(|c| c.folder == p && c.protocol == proto).cloned().unwrap_or(RemoteConnection {
                            id: RemoteConnection::cred_id(&p, proto),
                            folder: p.clone(),
                            protocol: proto,
                            ..Default::default()
                        })
                    })
                    .collect();
                st.cred_dialog = Some(CredDialog { path: here.clone(), logins, show_secret: false, confirm_force: false });
                ui.close_menu();
            }
            if ui.button("📁 New sub-folder...").clicked() {
                st.folder_dialog = Some(FolderDialog { parent: here.clone(), rename: None, name: String::new(), error: None });
                ui.close_menu();
            }
            ui.separator();
            if ui.button("📤 Export folder...").clicked() {
                st.export_dialog = Some(ExportDialog::new(here.clone()));
                ui.close_menu();
            }
            if ui.button("📥 Import here...").clicked() {
                ui.close_menu();
                if let Some(files) = pick_import_files() {
                    let mut d = ImportDialog::empty(&here);
                    d.load(files);
                    st.import_dialog = Some(d);
                }
            }
            ui.separator();
            if here[0] != NO_CUSTOMER || here.len() > 1 {
                if ui.button("✏ Rename...").clicked() {
                    st.folder_dialog = Some(FolderDialog { parent: here[..here.len() - 1].to_vec(), rename: Some(here.clone()), name: here.last().cloned().unwrap_or_default(), error: None });
                    ui.close_menu();
                }
            }
            if ui.button("🗑 Delete folder...").clicked() {
                st.delete_folder = Some(here.clone());
                ui.close_menu();
            }
        });
        path.pop();
    }
    for c in &node.items {
        let selected = st.selected.as_deref() == Some(c.id.as_str());
        let open = st.sessions.iter().any(|s| s.conn_id == c.id);
        ui.horizontal(|ui| {
            ui.set_max_width(ui.available_width());
            // Protocol icon: green when the port answers, grey otherwise
            let up = st.reachable(ui.ctx(), c);
            let (col, tip) = match up {
                Some(true) => (crate::ui::theme::rgb(20, 160, 60), format!("{}:{} answers", c.host, c.port())),
                Some(false) => (crate::ui::theme::rgb(160, 165, 172), format!("{}:{} does not answer", c.host, c.port())),
                None => (crate::ui::theme::rgb(200, 204, 210), "Checking...".to_string()),
            };
            ui.label(RichText::new(icon(c.protocol)).color(col)).on_hover_text(tip);
            let mut text = RichText::new(c.title());
            if open {
                text = text.bold().color(crate::ui::theme::rgb(0, 102, 204));
            }
            let r = ui.selectable_label(selected, text).interact(egui::Sense::click_and_drag());
            if r.drag_started() {
                egui::DragAndDrop::set_payload(ui.ctx(), DragItem::Conn(c.id.clone()));
            }
            ui.label(RichText::new(c.protocol.label()).small().color(crate::ui::theme::map(Color32::GRAY)));
            // Searching an IP: show the address that matched
            let q = st.filter.trim();
            if searching && crate::ui::tree::looks_like_ip(&q.to_lowercase()) {
                if let Some(ip) = matches_ip(&[c.host.trim().to_string()], q).or_else(|| st.resolved_match(c, q)) {
                    ui.label(RichText::new(ip).small().color(crate::ui::theme::rgb(0, 102, 204)));
                }
            }
            if !c.vm_uuid.is_empty() {
                ui.label(RichText::new("🔗").small()).on_hover_text("Linked to a hypervisor VM: same Remote Desktop login as its console");
            }
            for t in c.tags.iter().take(3) {
                let on = has_tag(&st.tag_filter, t);
                let mut text = RichText::new(format!("#{}", t)).small().color(crate::ui::theme::rgb(120, 90, 160));
                if on {
                    text = text.strong().underline();
                }
                let l = ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                if l.on_hover_text(if on { "Remove from the search" } else { "Show only the connections with this tag" }).clicked() {
                    toggle_tag(&mut st.tag_filter, t);
                }
            }
            if c.tags.len() > 3 {
                ui.label(RichText::new(format!("+{}", c.tags.len() - 3)).small().color(crate::ui::theme::rgb(120, 90, 160))).on_hover_text(c.tags[3..].join(", "));
            }
            let r = r.on_hover_text(format!(
                "{}:{} ({})\n{}{}",
                c.host,
                c.port(),
                c.protocol.label(),
                if c.username.is_empty() { String::new() } else { format!("User: {}\n", c.username) },
                c.description
            ));
            if r.clicked() {
                st.selected = Some(c.id.clone());
                st.active = st.sessions.iter().any(|s| s.conn_id == c.id).then(|| c.id.clone());
            }
            if r.double_clicked() {
                st.connect(c);
            }
            r.context_menu(|ui| {
                if ui.button("▶ Connect").clicked() {
                    st.connect(c);
                    ui.close_menu();
                }
                if ui.button("Connect in a new window").clicked() {
                    st.connect(c);
                    st.detach(&c.id);
                    ui.close_menu();
                }
                if c.protocol == RemoteProtocol::Ssh && ui.button("Open in the system terminal").on_hover_text(SYSTEM_SSH_HINT).clicked() {
                    st.system_ssh = Some(Box::new(c.with_inherited(&st.creds).0));
                    ui.close_menu();
                }
                if ui.button("✏ Edit...").clicked() {
                    st.editor = Some(Editor::new((*c).clone(), false));
                    ui.close_menu();
                }
                ui.menu_button("🏷 Tags", |ui| {
                    let mut own = c.tags.clone();
                    if st.tag_text.0 != c.id {
                        st.tag_text = (c.id.clone(), String::new());
                    }
                    let mut changed = ui.horizontal_wrapped(|ui| tag_field(ui, &mut own, &mut st.tag_text.1, tags)).inner;
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for (t, _) in tags {
                            let mut on = has_tag(&own, t);
                            if crate::ui::theme::checkbox(ui, &mut on, t).clicked() {
                                toggle_tag(&mut own, t);
                                changed = true;
                            }
                        }
                    });
                    if changed {
                        st.tag_save = Some(RemoteConnection { tags: own, ..(*c).clone() });
                    }
                });
                if ui.button("📋 Duplicate...").clicked() {
                    let mut d = (*c).clone();
                    d.id = new_id();
                    d.name = format!("{} (copy)", c.title());
                    d.vm_uuid.clear();
                    st.editor = Some(Editor::new(d, true));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("🗑 Delete...").clicked() {
                    st.confirm_delete = Some(c.id.clone());
                    ui.close_menu();
                }
            });
        });
    }
}

/// New sub-folder / rename / delete-folder windows.
fn folder_window(ctx: &egui::Context, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState, action: &mut RemoteAction) {
    if let Some(path) = st.delete_folder.clone() {
        let mut done = false;
        // Everything in it, also what the search or the tags hide in the tree
        let inside: Vec<&RemoteConnection> = remotes.iter().filter(|c| c.path().starts_with(&path)).collect();
        let sub = subfolders(remotes, folders, &path);
        let open = st.sessions.iter().filter(|s| inside.iter().any(|c| c.id == s.conn_id)).count();
        let logins = st.creds.iter().any(|c| split_folder(&c.folder).starts_with(&path));
        egui::Window::new("🗑 Delete folder").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(440.0);
            let red = crate::ui::theme::rgb(190, 40, 40);
            let name = path.join(" / ");
            if inside.is_empty() {
                ui.label(format!("Delete the empty folder '{}'?", name));
            } else {
                ui.label(RichText::new(format!("Delete the folder '{}' and all it holds?", name)).bold());
                ui.label(RichText::new(format!("⚠ {} connections and {} sub-folders are deleted. This cannot be undone.", inside.len(), sub)).bold().color(red));
                const SHOWN: usize = 8;
                for c in inside.iter().take(SHOWN) {
                    ui.label(format!("•  {}  ({})", c.title(), c.protocol.label()));
                }
                if inside.len() > SHOWN {
                    ui.label(format!("... and {} more", inside.len() - SHOWN));
                }
                if open > 0 {
                    ui.label(RichText::new(format!("{} open sessions are closed.", open)).color(red));
                }
            }
            if !inside.is_empty() || logins {
                ui.label(RichText::new("The saved credentials are deleted too, also from the shared configuration.").small().color(crate::ui::theme::map(Color32::GRAY)));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let text = if inside.is_empty() { "Delete".to_string() } else { format!("Delete {} connections", inside.len()) };
                if ui.button(RichText::new(text).color(crate::ui::theme::rgb(200, 40, 40))).clicked() {
                    *action = without_folder(remotes, folders, &st.creds, &path);
                    done = true;
                }
                done |= ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if done {
            st.delete_folder = None;
        }
    }
    let Some(d) = st.folder_dialog.as_mut() else { return };
    let mut open = true;
    let (mut ok, mut cancel) = (false, false);
    let title = match (&d.rename, d.parent.is_empty()) {
        (Some(_), _) => "✏ Rename folder",
        (None, true) => "📁 New customer folder",
        (None, false) => "📁 New sub-folder",
    };
    egui::Window::new(title).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        if !d.parent.is_empty() {
            ui.label(RichText::new(format!("In: {}", d.parent.join(" / "))).color(crate::ui::theme::map(Color32::GRAY)));
        }
        let r = ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("folder name").desired_width(260.0));
        r.request_focus();
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            ok = true;
        }
        if let Some(e) = &d.error {
            ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
        }
        ui.horizontal(|ui| {
            if ui.button(if d.rename.is_some() { "Rename" } else { "Create" }).clicked() {
                ok = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
    });
    if ok {
        let name = d.name.trim().to_string();
        if name.is_empty() || name.contains('/') || name == NO_CUSTOMER {
            d.error = Some("Enter a name without '/'.".into());
            return;
        }
        let mut to = d.parent.clone();
        to.push(name);
        match d.rename.clone() {
            Some(from) if from != to => {
                let (rs, fs, cs) = relocate(remotes, folders, &st.creds, &from, &to);
                *action = RemoteAction::Reorganize { remotes: rs, folders: fs, creds: cs, what: format!("Folder '{}' renamed to '{}'", from.join(" / "), to.join(" / ")) };
            }
            Some(_) => {}
            None => {
                let s = to.join("/");
                if !folders.contains(&s) {
                    let mut fs = folders.to_vec();
                    fs.push(s);
                    *action = RemoteAction::Reorganize { remotes: remotes.to_vec(), folders: fs, creds: st.creds.clone(), what: format!("Folder '{}' created", to.join(" / ")) };
                }
            }
        }
        st.folder_dialog = None;
    } else if cancel || !open {
        st.folder_dialog = None;
    }
}

// =============================================================================
// Central area: details, session tabs, the session itself
// =============================================================================

pub fn render_view(ui: &mut Ui, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState) -> RemoteAction {
    let mut action = RemoteAction::None;
    let now = ui.input(|i| i.time);

    // Session tabs
    if !st.fullscreen && !st.sessions.is_empty() {
        let mut close: Option<String> = None;
        ui.horizontal_wrapped(|ui| {
            for s in &mut st.sessions {
                let active = st.active.as_deref() == Some(s.conn_id.as_str());
                let dot = match s.status() {
                    VncStatus::Connected { .. } => crate::ui::theme::rgb(20, 160, 60),
                    VncStatus::Connecting { .. } => crate::ui::theme::rgb(200, 140, 20),
                    VncStatus::Disconnected { .. } => crate::ui::theme::rgb(210, 40, 40),
                };
                let font = egui::TextStyle::Button.resolve(ui.style());
                let mut tab = egui::text::LayoutJob::default();
                tab.append("⏺ ", 0.0, egui::TextFormat::simple(font.clone(), dot));
                tab.append(&s.title, 0.0, egui::TextFormat::simple(font, if active { ui.visuals().selection.stroke.color } else { ui.visuals().text_color() }));
                if s.detached {
                    tab.append("  (window)", 0.0, egui::TextFormat::simple(egui::FontId::proportional(10.5), crate::ui::theme::map(Color32::GRAY)));
                }
                if ui.selectable_label(active, tab).clicked() {
                    if s.detached {
                        s.raise = true;
                    } else {
                        st.active = Some(s.conn_id.clone());
                    }
                    st.selected = Some(s.conn_id.clone());
                }
                if crate::ui::close_x(ui, true).on_hover_text("Close this session").clicked() {
                    close = Some(s.conn_id.clone());
                }
                ui.add_space(6.0);
            }
        });
        if let Some(id) = close {
            st.close(&id);
        }
        ui.separator();
    }

    let active = st.active.clone().filter(|id| st.sessions.iter().any(|s| &s.conn_id == id && !s.detached));
    match active {
        Some(id) => {
            let conn = remotes.iter().find(|c| c.id == id).cloned();
            session_view(ui, st, &id, conn.as_ref(), now, &mut action);
        }
        None => {
            st.fullscreen = false;
            details_view(ui, remotes, st, &mut action);
        }
    }

    editor_window(ui.ctx(), remotes, folders, st, &mut action);
    delete_window(ui.ctx(), remotes, st, &mut action);
    action
}

fn details_view(ui: &mut Ui, remotes: &[RemoteConnection], st: &mut RemoteState, action: &mut RemoteAction) {
    let Some(c) = st.selected.as_ref().and_then(|id| remotes.iter().find(|r| &r.id == id)).cloned() else {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Remote connections").size(18.0).color(crate::ui::theme::rgb(30, 40, 55)));
            ui.add_space(6.0);
            ui.label(RichText::new("Select a machine in the tree (double click connects), or add one with ➕.").color(crate::ui::theme::map(Color32::GRAY)));
        });
        return;
    };
    ui.add_space(6.0);
    ui.label(RichText::new(format!("{} {}", icon(c.protocol), c.title())).size(20.0).bold().color(crate::ui::theme::rgb(30, 40, 55)));
    ui.add_space(8.0);
    egui::Grid::new("remote_details").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        let row = |ui: &mut Ui, k: &str, v: &str| {
            ui.label(RichText::new(k).color(crate::ui::theme::map(Color32::GRAY)));
            ui.label(v);
            ui.end_row();
        };
        row(ui, "Address:", &format!("{}:{}", c.host, c.port()));
        row(ui, "Protocol:", c.protocol.label());
        let (eff, from) = c.with_inherited(&st.creds);
        if !eff.username.is_empty() {
            let user = if eff.domain.is_empty() || c.protocol != RemoteProtocol::Rdp { eff.username.clone() } else { format!("{}\\{}", eff.domain, eff.username) };
            row(ui, "User:", &user);
        }
        if let Some(f) = &from {
            row(ui, "Login:", &format!("🔑 inherited from folder {}", f));
        }
        let saved = &c;
        let c = &eff;
        let auth = match (c.protocol, c.password.is_empty(), c.private_key.is_empty()) {
            (RemoteProtocol::Ssh, _, false) => "private key",
            (_, false, _) => "password saved",
            _ => "asked by the server / none",
        };
        row(ui, "Authentication:", auth);
        row(ui, "Customer:", if c.customer.is_empty() { "-" } else { &c.customer });
        if !c.folder.is_empty() {
            row(ui, "Folder:", &c.folder);
        }
        ui.label(RichText::new("Tags:").color(crate::ui::theme::map(Color32::GRAY)));
        if st.tag_text.0 != c.id {
            st.tag_text = (c.id.clone(), String::new());
        }
        let mut tags = c.tags.clone();
        if tag_editor(ui, &mut tags, &mut st.tag_text.1, &all_tags(remotes)) {
            // the connection as it is saved: `c` here carries the login of its folder
            *action = RemoteAction::Save(RemoteConnection { tags, ..saved.clone() });
        }
        ui.end_row();
        if !c.description.is_empty() {
            row(ui, "Description:", &c.description);
        }
    });
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button(RichText::new("▶ Connect").bold()).clicked() {
            st.connect(&c);
        }
        if ui.button("Connect in a new window").clicked() {
            st.connect(&c);
            st.detach(&c.id);
        }
        if c.protocol == RemoteProtocol::Ssh && ui.button("Open in the system terminal").on_hover_text(SYSTEM_SSH_HINT).clicked() {
            *action = RemoteAction::SystemSsh(Box::new(c.with_inherited(&st.creds).0));
        }
        if ui.button("✏ Edit...").clicked() {
            st.editor = Some(Editor::new(c.clone(), false));
        }
        if ui.button("🗑 Delete...").clicked() {
            st.confirm_delete = Some(c.id.clone());
        }
    });
}

const SYSTEM_SSH_HINT: &str = "ssh in the terminal of this PC. It asks for the password: the one saved here is not passed on";

/// The sessions detached from the main window, each in its own: call at every frame.
pub fn detached_windows(ctx: &egui::Context, remotes: &[RemoteConnection], st: &mut RemoteState) -> RemoteAction {
    let mut action = RemoteAction::None;
    let ids: Vec<String> = st.sessions.iter().filter(|s| s.detached).map(|s| s.conn_id.clone()).collect();
    for id in ids {
        let Some(s) = st.sessions.iter_mut().find(|s| s.conn_id == id) else { continue };
        let raise = std::mem::take(&mut s.raise);
        let title = s.title.clone();
        let conn = remotes.iter().find(|c| c.id == id);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("remote_window", id.as_str())), crate::branding::session_window(&title), |ctx, class| {
            let full = st.sessions.iter().any(|s| s.conn_id == id && s.window_full);
            let now = ctx.input(|i| i.time);
            if class == egui::ViewportClass::Embedded {
                // No separate windows on this system
                egui::Window::new(&title).id(egui::Id::new(("remote_window", id.as_str()))).default_size([760.0, 520.0]).show(ctx, |ui| session_view(ui, st, &id, conn, now, &mut action));
                return;
            }
            let frame = egui::Frame::default().fill(if full { Color32::BLACK } else { crate::ui::theme::page_solid() }).inner_margin(egui::Margin::same(if full { 0.0 } else { 6.0 }));
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| session_view(ui, st, &id, conn, now, &mut action));
            if raise {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                st.dock(&id);
            }
        });
    }
    action
}

/// A session with its bar, in the main window or in its own.
fn session_view(ui: &mut Ui, st: &mut RemoteState, id: &str, conn: Option<&RemoteConnection>, now: f64, action: &mut RemoteAction) {
    let Some(s) = st.sessions.iter().find(|s| s.conn_id == id) else { return };
    let detached = s.detached;
    let was = if detached { s.window_full } else { st.fullscreen };
    let mut full = was;
    session_body(ui, st, id, conn, &mut full, now, action);
    if full == was {
        return;
    }
    if !detached {
        st.fullscreen = full;
    } else if let Some(s) = st.sessions.iter_mut().find(|s| s.conn_id == id && s.detached) {
        s.window_full = full;
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(full));
    }
}

/// VNC clipboard: text copied on the remote machine goes to this PC, and the text of this PC to
/// the remote machine when its session takes the keyboard. (RDP has its own channel.)
fn vnc_clipboard(ctx: &egui::Context, v: &VncSession, capture: bool, had_keys: &mut bool) {
    if let Some(t) = v.take_cut_text().filter(|t| capture && !t.is_empty()) {
        ctx.copy_text(t);
    }
    if capture && !*had_keys {
        if let Some(t) = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).filter(|t| !t.is_empty()) {
            v.send_cut_text(&t);
        }
    }
    *had_keys = capture;
}

fn session_body(ui: &mut Ui, st: &mut RemoteState, id: &str, conn: Option<&RemoteConnection>, full: &mut bool, now: f64, action: &mut RemoteAction) {
    let fullscreen = *full;
    let Some(idx) = st.sessions.iter().position(|s| s.conn_id == id) else { return };

    // Ctrl+Enter: fullscreen on/off (not passed to the remote machine)
    let fs_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::Enter));
    if fs_key {
        *full = !*full;
    }

    let mut reconnect = false;
    let mut disconnect = false;
    let mut window = false;
    let detached = st.sessions[idx].detached;
    if !fullscreen {
        let s = &st.sessions[idx];
        let status = s.status();
        ui.horizontal(|ui| {
            ui.label(RichText::new(&s.title).bold().size(14.0));
            if let Some(c) = conn {
                ui.label(RichText::new(format!("{}:{} · {}", c.host, c.port(), c.protocol.label())).color(crate::ui::theme::map(Color32::GRAY)));
            }
            match &status {
                VncStatus::Connected { width, height, .. } => {
                    if matches!(s.kind, SessionKind::Ssh(_)) {
                        ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(30, 150, 60)).bold());
                    } else {
                        ui.label(RichText::new(format!("⏺ Live ({}x{})", width, height)).color(crate::ui::theme::rgb(30, 150, 60)).bold());
                    }
                }
                VncStatus::Connecting { .. } => {
                    ui.label(RichText::new("⏺ Connecting...").color(crate::ui::theme::rgb(200, 140, 20)).bold());
                }
                VncStatus::Disconnected { .. } => {
                    ui.label(RichText::new("🔴 Not connected").color(crate::ui::theme::rgb(210, 40, 40)));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new("✖ Disconnect").color(crate::ui::theme::rgb(200, 30, 30))).clicked() {
                    disconnect = true;
                }
                if ui.button("↻ Reconnect").clicked() {
                    reconnect = true;
                }
                if ui.button("Fullscreen (Ctrl+Enter)").clicked() {
                    *full = true;
                }
                if ui.button(if detached { "Back to the main window" } else { "Detach" }).on_hover_text(if detached { "Closing this window does the same" } else { "Show this session in a window of its own" }).clicked() {
                    window = true;
                }
                if let (SessionKind::Ssh(_), Some(c)) = (&s.kind, conn) {
                    if ui.button("System terminal").on_hover_text(SYSTEM_SSH_HINT).clicked() {
                        *action = RemoteAction::SystemSsh(Box::new(c.with_inherited(&st.creds).0));
                    }
                }
                if let SessionKind::Screen(live) = &s.kind {
                    let label = if live.is_rdp() { "Ctrl+Alt+End" } else { "Ctrl+Alt+Del" };
                    if ui.button(label).on_hover_text("Send the secure attention sequence").clicked() {
                        send_cad(live);
                    }
                }
            });
        });
        ui.add_space(4.0);
    }
    if disconnect {
        st.close(id);
        return;
    }
    if window {
        if detached {
            st.dock(id);
        } else {
            st.detach(id);
            *full = false;
        }
        ui.ctx().request_repaint();
        return;
    }
    if reconnect {
        if let Some(c) = conn {
            st.reopen(c);
        }
    }

    let avail = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail.x.max(200.0), avail.y.max(150.0)), egui::Sense::click_and_drag());
    let s = &mut st.sessions[idx];
    if let SessionKind::Opening(c) = &s.kind {
        s.kind = start(c, con::rdp_area(ui.ctx(), rect));
    }
    if resp.clicked() || resp.drag_started() {
        s.focused = true;
    } else if s.focused && !resp.hovered() && ui.input(|i| i.pointer.any_pressed()) {
        s.focused = false;
    }
    crate::ui::hold_keyboard(ui, resp.id, resp.clicked() || resp.drag_started(), &mut s.focused);
    match &s.kind {
        SessionKind::Ssh(_) => crate::ui::terminal::draw_ssh(ui, rect, &resp, s, fs_key, now, action),
        _ => draw_screen(ui, rect, &resp, s, fs_key, now, action),
    }
    if std::mem::take(&mut st.sessions[idx].reconnect_req) {
        if let Some(c) = conn {
            st.reopen(c);
        }
        return;
    }

    if *full {
        // Bar at the top edge to leave fullscreen
        let at_top = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.y <= rect.min.y + 6.0);
        let show_id = egui::Id::new(("remote_fs_bar_until", id));
        let mut until: f64 = ui.ctx().data(|d| d.get_temp(show_id)).unwrap_or(0.0);
        if at_top || fs_key {
            until = now + 3.0;
            ui.ctx().data_mut(|d| d.insert_temp(show_id, until));
        }
        if now < until {
            egui::Area::new(egui::Id::new(("remote_fs_bar", id)))
                .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 4.0))
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    let fr = egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&st.sessions[idx].title).bold());
                            ui.separator();
                            if ui.button("Exit fullscreen (Ctrl+Enter)").clicked() {
                                *full = false;
                            }
                            if let SessionKind::Screen(live) = &st.sessions[idx].kind {
                                if ui.button(if live.is_rdp() { "Ctrl+Alt+End" } else { "Ctrl+Alt+Del" }).clicked() {
                                    send_cad(live);
                                }
                            }
                        });
                    });
                    if fr.response.hovered() {
                        ui.ctx().data_mut(|d| d.insert_temp(show_id, now + 1.0));
                    }
                });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
    }
}

fn send_cad(live: &Live) {
    // RDP cannot carry Ctrl+Alt+Del: Ctrl+Alt+End is its equivalent
    let last = if live.is_rdp() { 0xCF } else { 0xD3 };
    if live.supports_scancodes() {
        for (down, xt) in [(true, 0x1D), (true, 0x38), (true, last), (false, last), (false, 0x38), (false, 0x1D)] {
            live.send_scancode(down, xt);
        }
    } else {
        for (down, k) in [(true, 0xFFE3), (true, 0xFFE9), (true, 0xFFFF), (false, 0xFFFF), (false, 0xFFE9), (false, 0xFFE3)] {
            live.send_key(down, k);
        }
    }
}

/// Picture of an RDP / VNC session, with mouse and keyboard.
fn draw_screen(ui: &mut Ui, rect: Rect, resp: &egui::Response, s: &mut RemoteSession, fs_key: bool, now: f64, action: &mut RemoteAction) {
    let _keep_colors = crate::ui::theme::keep();
    let painter = ui.painter().clone();
    let live = match &s.kind {
        SessionKind::Screen(l) => l.clone(),
        SessionKind::Failed(e) => {
            painter.rect_filled(rect, 4.0, crate::ui::theme::rgb(20, 14, 16));
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, format!("Cannot open the session\n\n{}", e), FontId::proportional(14.0), crate::ui::theme::rgb(240, 100, 100));
            return;
        }
        SessionKind::Ssh(_) | SessionKind::Opening(_) => return,
    };
    match live.status() {
        VncStatus::Connected { width: fb_w, height: fb_h, .. } => {
            painter.rect_filled(rect, 0.0, Color32::BLACK);
            let image_rect = con::fit_rect(rect, fb_w, fb_h, true, 1.0);

            // RDP follows the size of the area
            if let Live::Rdp(r) = &live {
                let want = con::rdp_area(ui.ctx(), rect);
                if (fb_w, fb_h) != (want.0 as u32, want.1 as u32) {
                    match s.rdp_pending {
                        Some((w, since)) if w == want => {
                            if now - since > 0.7 {
                                r.resize(want.0, want.1);
                            }
                        }
                        _ => s.rdp_pending = Some((want, now)),
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                } else {
                    s.rdp_pending = None;
                }
            }

            if let Ok(mut frame) = live.framebuffer().lock() {
                if frame.dirty || s.texture.is_none() || frame.version != s.last_version {
                    let img = egui::ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.pixels);
                    match &mut s.texture {
                        Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                        None => s.texture = Some(ui.ctx().load_texture(format!("remote_{}", s.conn_id), img, egui::TextureOptions::LINEAR)),
                    }
                    s.last_version = frame.version;
                    frame.dirty = false;
                }
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));

            if resp.hovered() || resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.hover_pos())) {
                    let x = ((pos.x - image_rect.min.x) / image_rect.width() * fb_w as f32).clamp(0.0, fb_w as f32 - 1.0) as u16;
                    let y = ((pos.y - image_rect.min.y) / image_rect.height() * fb_h as f32).clamp(0.0, fb_h as f32 - 1.0) as u16;
                    let mut mask = 0u8;
                    ui.input(|i| {
                        if i.pointer.primary_down() {
                            mask |= 1;
                        }
                        if i.pointer.middle_down() {
                            mask |= 2;
                        }
                        if i.pointer.secondary_down() {
                            mask |= 4;
                        }
                    });
                    live.send_pointer(mask, x, y);
                    let dy = ui.input(|i| i.raw_scroll_delta.y);
                    if dy != 0.0 {
                        s.wheel_acc += dy;
                        let notches = (s.wheel_acc / 50.0).trunc() as i32;
                        if notches != 0 {
                            s.wheel_acc -= notches as f32 * 50.0;
                            live.send_wheel(notches, mask, x, y);
                        }
                    }
                }
            }

            let capture = s.focused && ui.input(|i| i.focused);
            if capture {
                // Ctrl + - 0 are for the remote machine
                ui.ctx().options_mut(|o| o.zoom_with_keyboard = false);
            }
            if let Live::Vnc(v) = &live {
                vnc_clipboard(ui.ctx(), v, capture, &mut s.had_keys);
            }
            if !capture {
                for xt in s.pressed.drain() {
                    live.send_scancode(false, xt);
                }
            } else if live.supports_scancodes() {
                for (code, down) in con::frame_keys() {
                    if fs_key && matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
                        continue;
                    }
                    if let Some(xt) = con::keycode_to_xt(code) {
                        if down {
                            s.pressed.insert(xt);
                        } else if !s.pressed.remove(&xt) {
                            continue;
                        }
                        live.send_scancode(down, xt);
                    }
                }
            } else {
                ui.input(|i| {
                    for ev in &i.events {
                        match ev {
                            egui::Event::Key { key, pressed, .. } => {
                                let k = con::map_egui_key_to_x11(*key);
                                if k != 0 {
                                    live.send_key(*pressed, k);
                                }
                            }
                            egui::Event::Text(t) => {
                                for ch in t.chars() {
                                    let k = con::char_to_keysym(ch);
                                    live.send_key(true, k);
                                    live.send_key(false, k);
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }

            if let Some(t) = &s.texture {
                painter.image(t.id(), image_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            if !s.focused {
                focus_banner(&painter, rect);
            }
        }
        VncStatus::Connecting { message } => {
            painter.rect_filled(rect, 4.0, crate::ui::theme::rgb(12, 16, 23));
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, message, FontId::proportional(14.0), crate::ui::theme::rgb(0, 180, 255));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        VncStatus::Disconnected { error } => {
            let title = s.title.clone();
            disconnected(ui, rect, &title, error.as_deref(), &mut s.reconnect_req, action);
        }
    }
}

pub(crate) fn focus_banner(painter: &egui::Painter, rect: Rect) {
    let _keep_colors = crate::ui::theme::keep();
    let b = Rect::from_center_size(Pos2::new(rect.center().x, rect.min.y + 24.0), Vec2::new(320.0, 26.0));
    painter.rect_filled(b, 4.0, Color32::from_rgba_premultiplied(0, 0, 0, 180));
    painter.rect_stroke(b, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(0, 120, 215)));
    painter.text(b.center(), egui::Align2::CENTER_CENTER, "🖱 Click inside to capture keyboard & mouse", FontId::proportional(11.5), crate::ui::theme::rgb(220, 235, 255));
}

/// "Not connected" page: the app mark large in the middle, the reason below
/// and a Reconnect button; a certificate / host key not pinned yet gets a
/// "Verify fingerprint" button as well.
pub(crate) fn disconnected(ui: &mut Ui, rect: Rect, title: &str, error: Option<&str>, reconnect: &mut bool, action: &mut RemoteAction) {
    let _keep_colors = crate::ui::theme::keep();
    let dark = crate::ui::theme::is_dark();
    let (bg, fg, muted, warn) = if dark {
        (Color32::from_rgb(13, 17, 24), Color32::from_rgb(232, 238, 246), Color32::from_rgb(140, 152, 170), Color32::from_rgb(236, 128, 120))
    } else {
        (Color32::from_rgb(243, 246, 250), Color32::from_rgb(28, 38, 52), Color32::from_rgb(96, 108, 124), Color32::from_rgb(190, 50, 45))
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, bg);

    let untrusted = error.and_then(crate::net::parse_untrusted);
    let reason = match &untrusted {
        Some((key, _)) => format!("The identity of {} is not trusted yet.\nVerify its fingerprint to connect.", key),
        None => tidy_reason(error.unwrap_or("Session closed")),
    };

    // Block sizes, then the whole block is centred vertically.
    let logo = (rect.height() * 0.26).clamp(72.0, 190.0).min(rect.width() * 0.5);
    let wrap = (rect.width() - 80.0).clamp(160.0, 620.0);
    let centred = |text: String, size: f32, color: Color32| {
        let mut job = egui::text::LayoutJob::simple(text, FontId::proportional(size), color, wrap);
        job.halign = egui::Align::Center;
        ui.fonts(|f| f.layout_job(job))
    };
    let head = centred("Not connected".into(), 24.0, fg);
    let sub = centred(title.to_string(), 14.0, muted);
    let why = centred(reason, 13.0, warn);
    let btn_h = 34.0;
    let total = logo + 28.0 + head.size().y + 6.0 + sub.size().y + 18.0 + why.size().y + 26.0 + btn_h;
    let mut y = rect.center().y - total / 2.0;
    let cx = rect.center().x;

    crate::branding::mark_with_halo(ui, Pos2::new(cx, y + logo / 2.0), logo);
    y += logo + 28.0;

    let put = |g: std::sync::Arc<egui::Galley>, y: &mut f32, gap: f32| {
        let h = g.size().y;
        painter.galley(Pos2::new(cx, *y), g, fg);
        *y += h + gap;
    };
    put(head, &mut y, 6.0);
    put(sub, &mut y, 18.0);
    put(why, &mut y, 26.0);

    let primary = Color32::from_rgb(0, 120, 215);
    let has_verify = untrusted.is_some();
    let bw = 170.0;
    let gap = 12.0;
    let row = if has_verify { bw * 2.0 + gap } else { bw };
    let first = Rect::from_min_size(Pos2::new(cx - row / 2.0, y), Vec2::new(bw, btn_h));
    if let Some((key, fingerprint)) = untrusted {
        if ui.put(first, egui::Button::new(RichText::new("🔐 Verify fingerprint...").size(13.0).color(Color32::WHITE)).fill(primary).rounding(6.0)).clicked() {
            *action = RemoteAction::TrustCert { key, fingerprint };
        }
        let second = first.translate(Vec2::new(bw + gap, 0.0));
        if ui.put(second, egui::Button::new(RichText::new("↻ Reconnect").size(13.0).color(fg)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0_f32, muted)).rounding(6.0)).clicked() {
            *reconnect = true;
        }
    } else if ui.put(first, egui::Button::new(RichText::new("↻ Reconnect").size(13.0).color(Color32::WHITE)).fill(primary).rounding(6.0)).clicked() {
        *reconnect = true;
    }
}

/// Makes a backend error readable: `ended: Other("[Protocol independent error] X")`
/// becomes `ended: X`.
fn tidy_reason(s: &str) -> String {
    let mut out = s.trim().to_string();
    if let (Some(i), true) = (out.find("(\""), out.ends_with("\")")) {
        let inner = out[i + 2..out.len() - 2].replace("\\\"", "\"");
        let head = out[..i].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        out = format!("{}{}", head, inner);
    }
    if let (Some(k), Some(j)) = (out.find('['), out.find("] ")) {
        if k < j && out[k..j].to_ascii_lowercase().contains("error") {
            out = format!("{}{}", &out[..k], &out[j + 2..]);
        }
    }
    out
}

// =============================================================================
// Editor and delete confirmation
// =============================================================================

/// Folders a connection can go in: the saved ones and those of the connections, with their parents.
fn destinations(remotes: &[RemoteConnection], folders: &[String]) -> Vec<String> {
    let mut v: std::collections::BTreeSet<String> = Default::default();
    for p in remotes.iter().map(|r| r.path()).chain(folders.iter().map(|f| split_folder(f))) {
        for n in 1..=p.len() {
            v.insert(p[..n].join("/"));
        }
    }
    v.into_iter().collect()
}

/// Connection already in Remote for the same machine, not linked to a VM yet.
fn same_machine<'a>(remotes: &'a [RemoteConnection], c: &RemoteConnection) -> Option<&'a RemoteConnection> {
    let host = c.host.trim();
    remotes.iter().find(|r| r.vm_uuid.is_empty() && r.protocol == c.protocol && !host.is_empty() && r.host.trim().eq_ignore_ascii_case(host))
}

pub fn editor_window(ctx: &egui::Context, remotes: &[RemoteConnection], folders: &[String], st: &mut RemoteState, action: &mut RemoteAction) {
    let Some(ed) = st.editor.as_mut() else { return };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    let mut link: Option<RemoteConnection> = None;
    let places = destinations(remotes, folders);
    let of_vm = ed.is_new && !ed.conn.vm_uuid.is_empty();
    egui::Window::new(if of_vm { "🔗 Add the VM to Remote" } else if ed.is_new { "➕ New remote connection" } else { "✏ Edit remote connection" })
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let c = &mut ed.conn;
            if of_vm {
                if c.host.trim().is_empty() {
                    ui.colored_label(crate::ui::theme::rgb(180, 100, 0), "The guest tools report no IP address for this VM: type its address or host name.");
                }
                if let Some(r) = same_machine(remotes, c) {
                    ui.horizontal(|ui| {
                        ui.label(format!("Same address already in Remote: {}", r.path_label()));
                        if ui.button("🔗 Use that one").on_hover_text("Link the existing connection, with its login, to this VM instead of adding a new one").clicked() {
                            link = Some(RemoteConnection { vm_uuid: c.vm_uuid.clone(), ..r.clone() });
                        }
                    });
                }
                ui.add_space(4.0);
            }
            egui::Grid::new("remote_editor").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Name:");
                ui.add(egui::TextEdit::singleline(&mut c.name).hint_text("shown in the tree (default: host)").desired_width(320.0));
                ui.end_row();
                ui.label("Put it in:");
                egui::ComboBox::from_id_salt("remote_place_pick").selected_text(c.path().join(" / ")).width(320.0).height(320.0).show_ui(ui, |ui| {
                    let here = c.path().join("/");
                    for p in &places {
                        if ui.selectable_label(&here == p, p.replace('/', " / ")).clicked() {
                            place(c, &split_folder(p));
                        }
                    }
                });
                ui.end_row();
                ui.label("Customer:");
                ui.add(egui::TextEdit::singleline(&mut c.customer).hint_text("or type a new one").desired_width(320.0));
                ui.end_row();
                ui.label("Folder:");
                ui.add(egui::TextEdit::singleline(&mut c.folder).hint_text("sub-folders under the customer, e.g. Site A/Servers").desired_width(320.0));
                ui.end_row();
                ui.label("Host / IP:");
                ui.add(egui::TextEdit::singleline(&mut c.host).desired_width(320.0));
                ui.end_row();
                ui.label("Protocol:");
                ui.horizontal(|ui| {
                    for p in RemoteProtocol::ALL {
                        ui.radio_value(&mut c.protocol, p, p.label());
                    }
                    ui.label("Port:");
                    ui.add(egui::TextEdit::singleline(&mut ed.port_text).hint_text(c.protocol.default_port().to_string()).desired_width(60.0));
                });
                ui.end_row();
                if c.has_no_login() {
                    if let (_, Some(from)) = c.with_inherited(&st.creds) {
                        ui.label("");
                        ui.label(RichText::new(format!("🔑 Login inherited from folder {} (fill in to override)", from)).color(crate::ui::theme::rgb(0, 110, 60)));
                        ui.end_row();
                    }
                }
                ui.label("User name:");
                ui.add(egui::TextEdit::singleline(&mut c.username).hint_text(if c.protocol == RemoteProtocol::Vnc { "not used by VNC" } else { "" }).desired_width(320.0));
                ui.end_row();
                ui.label("Password:");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.password).password(!ed.show_secret).desired_width(260.0));
                    crate::ui::theme::checkbox(ui, &mut ed.show_secret, "show");
                });
                ui.end_row();
                if c.protocol == RemoteProtocol::Rdp {
                    ui.label("Domain:");
                    ui.add(egui::TextEdit::singleline(&mut c.domain).hint_text("optional").desired_width(320.0));
                    ui.end_row();
                }
                if c.protocol == RemoteProtocol::Ssh {
                    ui.label("Private key:");
                    ui.vertical(|ui| {
                        if ed.show_secret || c.private_key.is_empty() {
                            ui.add(egui::TextEdit::multiline(&mut c.private_key).hint_text("-----BEGIN OPENSSH PRIVATE KEY-----\n... (paste, or leave empty for password login)").desired_rows(4).desired_width(320.0).font(egui::TextStyle::Monospace));
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("🔑 key saved").color(crate::ui::theme::rgb(30, 130, 60)));
                                if ui.small_button("Remove").clicked() {
                                    c.private_key.clear();
                                }
                            });
                        }
                        if ui.button("📂 Load key file...").on_hover_text("Choose the private key file on this PC").clicked() {
                            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
                            let mut dlg = rfd::FileDialog::new().set_title("Choose the SSH private key");
                            if let Some(dir) = home.map(|h| h.join(".ssh")).filter(|d| d.is_dir()) {
                                dlg = dlg.set_directory(dir);
                            }
                            if let Some(p) = dlg.pick_file() {
                                match std::fs::read_to_string(&p) {
                                    Ok(k) if k.contains("PRIVATE KEY") || k.trim_start().starts_with("PuTTY-User-Key-File-") => {
                                        c.private_key = k;
                                        ed.error = None;
                                    }
                                    Ok(_) => ed.error = Some(format!("{} is not a private key file (the .pub file is the public key)", p.display())),
                                    Err(e) => ed.error = Some(format!("Cannot read {}: {}", p.display(), e)),
                                }
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("Key passphrase:");
                    ui.add(egui::TextEdit::singleline(&mut c.key_passphrase).password(!ed.show_secret).hint_text("if the key is protected").desired_width(320.0));
                    ui.end_row();
                }
                ui.label("Tags:");
                // its own column: the row grows with the lines of tags
                ui.vertical(|ui| {
                    ui.set_width(320.0);
                    tag_editor(ui, &mut c.tags, &mut ed.tags_text, &all_tags(remotes));
                });
                ui.end_row();
                ui.label("Description:");
                ui.add(egui::TextEdit::multiline(&mut c.description).desired_rows(2).desired_width(320.0));
                ui.end_row();
            });
            ui.label(RichText::new("Passwords and keys are stored encrypted, and shared only through the encrypted shared configuration.").small().color(crate::ui::theme::map(Color32::GRAY)));
            if let Some(e) = &ed.error {
                ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new(if ed.connect { "💾 Save and connect" } else { "💾 Save" }).bold()).clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if let Some(r) = link {
        st.selected = Some(r.id.clone());
        st.connect_after = ed.connect.then(|| r.id.clone());
        *action = RemoteAction::Save(r);
        st.editor = None;
    } else if save {
        let no_login = {
            let c = ed.conn.with_inherited(&st.creds).0;
            c.protocol == RemoteProtocol::Ssh && c.username.trim().is_empty()
        };
        let ed = st.editor.as_mut().unwrap();
        let port = ed.port_text.trim();
        let parsed_port = if port.is_empty() { Some(0) } else { port.parse::<u16>().ok() };
        let host = ed.conn.host.trim().to_string();
        if host.is_empty() || !crate::net::is_safe_host(&host) {
            ed.error = Some("Enter a valid host name or IP address.".into());
        } else if parsed_port.is_none() {
            ed.error = Some("The port must be a number from 1 to 65535 (empty = default).".into());
        } else if ed.connect && no_login {
            ed.error = Some("Enter the user name, or choose a folder that has an SSH login.".into());
        } else {
            let mut c = ed.conn.clone();
            c.host = host;
            c.port = parsed_port.unwrap_or(0);
            c.name = c.name.trim().to_string();
            c.customer = c.customer.trim().to_string();
            c.folder = c.folder.split('/').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/");
            // typed and not added yet
            add_tags(&mut c.tags, &ed.tags_text, &all_tags(remotes));
            st.selected = Some(c.id.clone());
            st.connect_after = ed.connect.then(|| c.id.clone());
            *action = RemoteAction::Save(c);
            st.editor = None;
        }
    } else if cancel || !open {
        st.editor = None;
    }
}

fn delete_window(ctx: &egui::Context, remotes: &[RemoteConnection], st: &mut RemoteState, action: &mut RemoteAction) {
    let Some(id) = st.confirm_delete.clone() else { return };
    let Some(c) = remotes.iter().find(|r| r.id == id) else {
        st.confirm_delete = None;
        return;
    };
    let mut done = false;
    egui::Window::new("🗑 Delete remote connection")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(format!("Delete '{}' ({}:{}, {})?", c.title(), c.host, c.port(), c.protocol.label()));
            ui.label(RichText::new("Its saved credentials are deleted too, also from the shared configuration.").small().color(crate::ui::theme::map(Color32::GRAY)));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Delete").color(crate::ui::theme::rgb(200, 40, 40))).clicked() {
                    *action = RemoteAction::Delete(id.clone());
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
    if done {
        st.confirm_delete = None;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tidy_reason_unwraps_backend_errors() {
        assert_eq!(
            super::tidy_reason("Remote Desktop session ended: Other(\"[Protocol independent error] The user logged off\")"),
            "Remote Desktop session ended: The user logged off"
        );
        assert_eq!(super::tidy_reason("Connection refused"), "Connection refused");
    }

    use super::*;

    #[test]
    fn search_covers_tags_customer_and_protocol() {
        let c = RemoteConnection { name: "db01".into(), host: "10.0.0.5".into(), customer: "ACME".into(), tags: vec!["sql".into()], protocol: RemoteProtocol::Ssh, ..Default::default() };
        assert!(matches(&c, "acme"));
        assert!(matches(&c, "SQL"));
        assert!(matches(&c, "ssh"));
        assert!(matches(&c, "10.0.0"));
        assert!(!matches(&c, "rdp"));
        assert!(matches(&c, "#Sq"));
        assert!(!matches(&c, "#acme"), "only the tags");
    }

    #[test]
    fn tags_are_counted_and_added_once() {
        let r = |tags: &[&str]| RemoteConnection { tags: tags.iter().map(|t| t.to_string()).collect(), ..Default::default() };
        let all = all_tags(&[r(&["SQL", "prod"]), r(&["sql", "Sql"]), r(&[])]);
        assert_eq!(all, [("prod".to_string(), 1), ("SQL".to_string(), 2)]);
        let mut t = vec!["prod".to_string()];
        assert!(add_tags(&mut t, " #sql, PROD ,new one,, new one", &all));
        assert_eq!(t, ["prod", "SQL", "new one"]);
        assert!(!add_tags(&mut t, "Sql, #", &all));
        toggle_tag(&mut t, "sql");
        assert_eq!(t, ["prod", "new one"]);
    }

    fn frame_texts(ctx: &egui::Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) -> Vec<(String, Pos2)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(700.0, 500.0))), events, focused: true, ..Default::default() };
        let out = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| add(ui));
        });
        let mut v = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut v));
        v
    }

    fn click(pos: Pos2) -> [egui::Event; 3] {
        let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        [egui::Event::PointerMoved(pos), b(true), b(false)]
    }

    #[test]
    fn a_click_on_a_tag_filters_the_tree() {
        // unusable port: no reachability test leaves this PC
        let r = |id: &str, tags: &[&str]| RemoteConnection { id: id.into(), name: id.into(), host: "127.0.0.1".into(), port: 9, customer: "ACME".into(), tags: tags.iter().map(|t| t.to_string()).collect(), ..Default::default() };
        let remotes = [r("db01", &["sql", "prod"]), r("web01", &["prod"]), r("nas", &[])];
        let ctx = egui::Context::default();
        let mut st = RemoteState::default();
        let run = |st: &mut RemoteState, ev| frame_texts(&ctx, ev, |ui| { render_tree(ui, &remotes, &[], st); });
        run(&mut st, vec![]);
        let t = run(&mut st, vec![]);
        let find = |t: &[(String, Pos2)], s: &str| t.iter().find(|x| x.0 == s).map(|x| x.1);
        assert!(find(&t, "nas").is_some());
        for e in click(find(&t, "#sql").unwrap()) {
            run(&mut st, vec![e]);
        }
        assert_eq!(st.tag_filter, ["sql"]);
        run(&mut st, vec![]);
        let t = run(&mut st, vec![]);
        assert!(find(&t, "db01").is_some() && find(&t, "web01").is_none() && find(&t, "nas").is_none());
        // the list of the tags, from its button
        for e in click(find(&t, "🏷 1").unwrap()) {
            run(&mut st, vec![e]);
        }
        run(&mut st, vec![]);
        let t = run(&mut st, vec![]);
        assert!(find(&t, "sql (1)").is_some());
        for e in click(find(&t, "prod (2)").unwrap()) {
            run(&mut st, vec![e]);
        }
        assert_eq!(st.tag_filter, ["sql", "prod"], "the list stays open for more");
    }

    #[test]
    fn only_the_machines_that_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let up = listener.local_addr().unwrap().port();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let conn = |name: &str, port: u16| RemoteConnection { id: name.into(), name: name.into(), host: "127.0.0.1".into(), port, customer: "ACME".into(), ..Default::default() };
        let remotes = [conn("alive", up), conn("dead", closed)];
        let folders = ["ACME/Empty".to_string()];
        let ctx = egui::Context::default();
        let texts = |st: &mut RemoteState, ev| -> Vec<(String, Pos2)> { frame_texts(&ctx, ev, |ui| { render_tree(ui, &remotes, &folders, st); }) };
        let has = |t: &[(String, Pos2)], s: &str| t.iter().any(|x| x.0 == s);
        let mut st = RemoteState::default();
        texts(&mut st, vec![]);
        let t = texts(&mut st, vec![]);
        assert!(has(&t, "alive") && has(&t, "dead"));
        let at = t.iter().find(|x| x.0 == "Reachable only").unwrap().1;
        for e in click(at) {
            texts(&mut st, vec![e]);
        }
        assert!(st.only_reachable);
        let start = std::time::Instant::now();
        let mut t = texts(&mut st, vec![]);
        while !has(&t, "1 of 2 answer") {
            assert!(start.elapsed().as_secs() < 10, "{t:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
            t = texts(&mut st, vec![]);
        }
        assert!(has(&t, "alive") && !has(&t, "dead") && !t.iter().any(|x| x.0.contains("Empty")), "{t:?}");
        // checked again: it does not disappear meanwhile
        for r in st.reach.lock().unwrap().values_mut() {
            r.checking = true;
        }
        assert!(has(&texts(&mut st, vec![]), "alive"));
    }

    #[test]
    fn a_full_folder_is_deleted_after_a_warning() {
        let conn = |id: &str, customer: &str, folder: &str| RemoteConnection { id: id.into(), name: id.into(), host: "h".into(), customer: customer.into(), folder: folder.into(), ..Default::default() };
        let remotes = [conn("a", "ACME", "Site"), conn("b", "ACME", "Site/Servers"), conn("c", "ACME", "Site2"), conn("d", "Beta", "Site"), conn("e", "", "")];
        let folders = ["ACME/Site/Empty".to_string(), "Beta/Lab".to_string()];
        let cred = |f: &str| RemoteConnection { id: f.into(), folder: f.into(), ..Default::default() };
        let site = vec!["ACME".to_string(), "Site".to_string()];
        assert_eq!(subfolders(&remotes, &folders, &site), 2);
        let mut st = RemoteState { delete_folder: Some(site), creds: vec![cred("ACME"), cred("ACME/Site")], ..Default::default() };
        let ctx = egui::Context::default();
        let run = |st: &mut RemoteState, ev| {
            let mut action = RemoteAction::None;
            let t = frame_texts(&ctx, ev, |ui| folder_window(ui.ctx(), &remotes, &folders, st, &mut action));
            (t, action)
        };
        run(&mut st, vec![]);
        let t = run(&mut st, vec![]).0;
        assert!(t.iter().any(|x| x.0.contains("2 connections and 2 sub-folders are deleted")), "{t:?}");
        let del = t.iter().find(|x| x.0 == "Delete 2 connections").unwrap().1;
        let done = click(del).into_iter().map(|e| run(&mut st, vec![e]).1).find(|a| !matches!(a, RemoteAction::None));
        let Some(RemoteAction::Reorganize { remotes: r, folders: f, creds, .. }) = done else { panic!("not deleted") };
        assert_eq!(r.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["c", "d", "e"], "a folder with a similar name is not touched");
        assert_eq!(f, ["Beta/Lab", "ACME"]);
        assert_eq!(creds.iter().map(|c| c.folder.as_str()).collect::<Vec<_>>(), ["ACME"]);
        assert!(st.delete_folder.is_none());
        // the connections without a customer, as a whole
        let RemoteAction::Reorganize { remotes: r, folders: f, .. } = without_folder(&remotes, &folders, &[], &[NO_CUSTOMER.to_string()]) else { panic!() };
        assert_eq!((r.len(), f.len()), (4, 2));
    }

    #[test]
    fn a_tag_added_in_the_details_does_not_copy_the_folder_login() {
        let c = RemoteConnection { id: "a".into(), name: "db01".into(), host: "127.0.0.1".into(), port: 9, customer: "ACME".into(), ..Default::default() };
        let cred = RemoteConnection { id: RemoteConnection::cred_id("ACME", c.protocol), folder: "ACME".into(), protocol: c.protocol, username: "admin".into(), password: "folder-pw".into(), ..Default::default() };
        let mut st = RemoteState { selected: Some("a".into()), creds: vec![cred], tag_text: ("a".into(), "sql".into()), ..Default::default() };
        let remotes = [c];
        let ctx = egui::Context::default();
        let run = |st: &mut RemoteState, ev| {
            let mut action = RemoteAction::None;
            let t = frame_texts(&ctx, ev, |ui| details_view(ui, &remotes, st, &mut action));
            (t, action)
        };
        run(&mut st, vec![]);
        let t = run(&mut st, vec![]).0;
        let plus = t.iter().find(|x| x.0 == "➕").unwrap().1;
        let mut saved = None;
        for e in click(plus) {
            if let RemoteAction::Save(c) = run(&mut st, vec![e]).1 {
                saved = Some(c);
            }
        }
        let c = saved.expect("saved");
        assert_eq!(c.tags, ["sql"]);
        assert!(c.username.is_empty() && c.password.is_empty());
    }

    #[test]
    fn a_vm_can_go_in_any_folder() {
        let mut r = RemoteConnection { id: "1".into(), host: "srv.example".into(), customer: "Acme".into(), folder: "Site A/Servers".into(), protocol: RemoteProtocol::Ssh, ..Default::default() };
        let d = destinations(&[r.clone()], &["Beta/Lab".into()]);
        assert_eq!(d, ["Acme", "Acme/Site A", "Acme/Site A/Servers", "Beta", "Beta/Lab"]);
        let vm = RemoteConnection { host: " SRV.example".into(), vm_uuid: "vm".into(), protocol: RemoteProtocol::Ssh, ..Default::default() };
        assert_eq!(same_machine(&[r.clone()], &vm).map(|c| c.id.as_str()), Some("1"));
        assert!(same_machine(&[r.clone()], &RemoteConnection { protocol: RemoteProtocol::Rdp, ..vm.clone() }).is_none());
        r.vm_uuid = "other".into();
        assert!(same_machine(&[r.clone()], &vm).is_none(), "already another VM");
        assert!(same_machine(&[RemoteConnection { protocol: RemoteProtocol::Ssh, ..Default::default() }], &RemoteConnection { host: String::new(), ..vm }).is_none());
    }

    /// One frame of an SSH session next to a button, as in the app.
    fn ssh_frame(ctx: &egui::Context, st: &mut RemoteState, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))), events, focused: true, ..Default::default() };
        ctx.run(input, |ctx| {
            egui::TopBottomPanel::top("menu").show(ctx, |ui| ui.button("Menu"));
            egui::CentralPanel::default().show(ctx, |ui| session_view(ui, st, "a", None, 0.0, &mut RemoteAction::None));
        })
    }

    fn ssh_state(text: &str) -> (RemoteState, tokio::sync::mpsc::UnboundedReceiver<crate::ssh::Input>) {
        let (ssh, rx) = SshSession::fake(text);
        let s = RemoteSession { conn_id: "a".into(), title: "a".into(), kind: SessionKind::Ssh(Arc::new(ssh)), texture: None, last_version: 0, focused: true, pressed: HashSet::new(), rdp_pending: None, wheel_acc: 0.0, reconnect_req: false, detached: false, window_full: false, raise: false, had_keys: false };
        (RemoteState { sessions: vec![s], active: Some("a".into()), ..Default::default() }, rx)
    }

    fn key(key: Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn sent(rx: &mut tokio::sync::mpsc::UnboundedReceiver<crate::ssh::Input>) -> Vec<u8> {
        let mut out = Vec::new();
        while let Ok(c) = rx.try_recv() {
            if let crate::ssh::Input::Data(b) = c {
                out.extend(b);
            }
        }
        out
    }

    #[test]
    fn tab_stays_in_the_ssh_console() {
        let (mut st, mut rx) = ssh_state("$ ");
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ssh_frame(&ctx, &mut st, vec![]);
        }
        let own = ctx.memory(|m| m.focused()).expect("the console has the focus");
        for k in [Key::Tab, Key::ArrowUp, Key::Escape, Key::Tab] {
            ssh_frame(&ctx, &mut st, vec![key(k, egui::Modifiers::NONE)]);
            assert_eq!(ctx.memory(|m| m.focused()), Some(own), "{:?} moved the focus to the app", k);
        }
        assert_eq!(sent(&mut rx), b"\t\x1b[A\x1b\t");
        // a text field takes the keyboard away from the console
        ctx.memory_mut(|m| m.request_focus(egui::Id::new("field")));
        ssh_frame(&ctx, &mut st, vec![key(Key::Tab, egui::Modifiers::NONE)]);
        assert!(!st.sessions[0].focused);
        assert!(sent(&mut rx).is_empty());
    }

    #[test]
    fn a_session_moves_to_its_window_and_back() {
        let (mut st, _rx) = ssh_state("$ ");
        let (ssh, _rx2) = SshSession::fake("$ ");
        st.sessions.push(RemoteSession { conn_id: "b".into(), title: "b".into(), kind: SessionKind::Ssh(Arc::new(ssh)), texture: None, last_version: 0, focused: false, pressed: HashSet::new(), rdp_pending: None, wheel_acc: 0.0, reconnect_req: false, detached: false, window_full: false, raise: false, had_keys: false });
        st.fullscreen = true;
        st.detach("a");
        assert_eq!(st.active.as_deref(), Some("b"), "the main window shows another session");
        assert!(!st.fullscreen);
        st.detach("b");
        assert_eq!(st.active, None);
        assert!(!st.captures_keyboard());
        // connecting again brings the window up, instead of a second session
        st.connect(&RemoteConnection { id: "a".into(), ..Default::default() });
        assert_eq!((st.sessions.len(), st.active.as_deref()), (2, None));
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))), ..Default::default() };
        let _ = ctx.run(input, |ctx| {
            detached_windows(ctx, &[], &mut st);
        });
        assert!(st.sessions.iter().all(|s| s.detached && matches!(s.status(), VncStatus::Connected { .. })));
        st.dock("a");
        assert_eq!(st.active.as_deref(), Some("a"));
        st.close("a");
        assert_eq!(st.active, None, "b is still in its window");
    }

    #[test]
    fn dragging_in_the_ssh_console_copies() {
        let (mut st, mut rx) = ssh_state("hello world\r\nsecond line");
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ssh_frame(&ctx, &mut st, vec![]);
        }
        let area = ctx.read_response(ctx.memory(|m| m.focused()).unwrap()).unwrap().rect.shrink(4.0);
        let (cw, ch) = crate::ui::terminal::cell_size(&ctx);
        let at = |row: f32, col: f32| area.min + Vec2::new(col * cw, (row + 0.5) * ch);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let (a, b) = (at(0.0, 6.0), at(1.0, 6.0));
        ssh_frame(&ctx, &mut st, vec![egui::Event::PointerMoved(a)]);
        ssh_frame(&ctx, &mut st, vec![button(a, true)]);
        ssh_frame(&ctx, &mut st, vec![egui::Event::PointerMoved(b)]);
        ssh_frame(&ctx, &mut st, vec![egui::Event::PointerMoved(b)]);
        let o = ssh_frame(&ctx, &mut st, vec![button(b, false)]);
        assert_eq!(o.platform_output.copied_text, "world\nsecond");
        // Ctrl+Shift+C copies again, Ctrl+C is still the interrupt
        let shift = egui::Modifiers { shift: true, ..egui::Modifiers::CTRL };
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))), events: vec![egui::Event::Copy], modifiers: shift, focused: true, ..Default::default() };
        let mut run = |raw: egui::RawInput| {
            ctx.run(raw, |ctx| {
                egui::TopBottomPanel::top("menu").show(ctx, |ui| ui.button("Menu"));
                egui::CentralPanel::default().show(ctx, |ui| session_view(ui, &mut st, "a", None, 0.0, &mut RemoteAction::None));
            })
        };
        assert_eq!(run(raw.clone()).platform_output.copied_text, "world\nsecond");
        assert!(sent(&mut rx).is_empty());
        raw.modifiers = egui::Modifiers::CTRL;
        assert_eq!(run(raw).platform_output.copied_text, "");
        assert_eq!(sent(&mut rx), [3]);
    }

    #[test]
    fn rdp_waits_for_its_area() {
        let mut st = RemoteState::default();
        let c = RemoteConnection { id: "a".into(), host: "192.0.2.1".into(), protocol: RemoteProtocol::Rdp, ..Default::default() };
        st.connect(&c);
        assert!(matches!(st.sessions[0].kind, SessionKind::Opening(_)), "no logon before the size is known");
        assert!(matches!(st.sessions[0].status(), VncStatus::Connecting { .. }));
    }

    #[test]
    fn search_by_ip_covers_host_names() {
        let st = RemoteState::default();
        let c = RemoteConnection { name: "files".into(), host: "localhost".into(), ..Default::default() };
        assert!(!matches(&c, "127.0.0.1"));
        let ctx = egui::Context::default();
        assert!(st.resolve_names(&ctx, std::slice::from_ref(&c)));
        for _ in 0..100 {
            if !st.resolve_names(&ctx, std::slice::from_ref(&c)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(st.resolved_match(&c, "127.0.0").as_deref(), Some("127.0.0.1"));
        assert_eq!(st.resolved_match(&c, "10.0.0"), None);
    }

    #[test]
    fn folders_move_with_their_connections() {
        let a = RemoteConnection { id: "a".into(), customer: "ACME".into(), folder: "Site A/DB".into(), ..Default::default() };
        let b = RemoteConnection { id: "b".into(), customer: "Other".into(), ..Default::default() };
        let folders = vec!["ACME/Site A/Empty".to_string()];
        let from: Vec<String> = vec!["ACME".into(), "Site A".into()];
        let to: Vec<String> = vec!["Other".into(), "Moved".into()];
        let creds = vec![RemoteConnection { id: RemoteConnection::cred_id("ACME/Site A", RemoteProtocol::Ssh), folder: "ACME/Site A".into(), protocol: RemoteProtocol::Ssh, username: "root".into(), ..Default::default() }];
        let (rs, fs, cs) = relocate(&[a, b], &folders, &creds, &from, &to);
        assert_eq!(cs[0].folder, "Other/Moved");
        assert_eq!(cs[0].id, RemoteConnection::cred_id("Other/Moved", RemoteProtocol::Ssh));
        assert_eq!(rs[0].customer, "Other");
        assert_eq!(rs[0].folder, "Moved/DB");
        assert_eq!(rs[1].folder, "");
        assert!(fs.contains(&"Other/Moved/Empty".to_string()) && fs.contains(&"Other/Moved".to_string()));
        // a connection dropped on a folder
        let m = move_item(&rs, &fs, &[], DragItem::Conn("b".into()), &["ACME".to_string(), "X".to_string()]);
        let RemoteAction::Reorganize { remotes, .. } = m else { panic!() };
        assert_eq!((remotes[1].customer.as_str(), remotes[1].folder.as_str()), ("ACME", "X"));
        // a folder never goes into itself
        assert_eq!(move_item(&rs, &fs, &[], DragItem::Folder(to.clone()), &to), RemoteAction::None);
        // the "no customer" node empties the customer
        let mut c = RemoteConnection::default();
        place(&mut c, &[NO_CUSTOMER.to_string(), "Lab".to_string()]);
        assert_eq!((c.customer.as_str(), c.folder.as_str()), ("", "Lab"));
    }

    #[test]
    fn folder_logins_forced_on_descendants() {
        let mk = |id: &str, folder: &str, proto: RemoteProtocol, user: &str| RemoteConnection { id: id.into(), host: id.into(), customer: "Acme".into(), folder: folder.into(), protocol: proto, username: user.into(), password: if user.is_empty() { String::new() } else { "p".into() }, ..Default::default() };
        let rs = vec![mk("a", "Site", RemoteProtocol::Rdp, "old"), mk("b", "Site", RemoteProtocol::Ssh, "root"), mk("c", "", RemoteProtocol::Rdp, ""), mk("d", "", RemoteProtocol::Rdp, "x")];
        let mut other = mk("o", "", RemoteProtocol::Rdp, "keep");
        other.customer = "Other".into();
        let mut rs = rs;
        rs.push(other);
        let sub = RemoteConnection { id: RemoteConnection::cred_id("Acme/Site", RemoteProtocol::Rdp), folder: "Acme/Site".into(), protocol: RemoteProtocol::Rdp, username: "site".into(), ..Default::default() };
        let sub_ssh = RemoteConnection { folder: "Acme/Site".into(), protocol: RemoteProtocol::Ssh, username: "ssh".into(), ..sub.clone() };
        let login = RemoteConnection { id: RemoteConnection::cred_id("Acme", RemoteProtocol::Rdp), folder: "Acme".into(), protocol: RemoteProtocol::Rdp, username: "admin".into(), password: "pw".into(), ..Default::default() };
        let (rs2, cs, n, m) = force_down(&rs, &[sub, sub_ssh], &["Acme".to_string()], &[login]);
        assert_eq!((n, m), (2, 1), "a and d lose their RDP login, Acme/Site its RDP folder login");
        assert!(rs2[0].username.is_empty() && rs2[3].username.is_empty());
        assert_eq!(rs2[1].username, "root", "SSH untouched");
        assert_eq!(rs2[4].username, "keep", "other customers untouched");
        assert!(cs.iter().any(|c| c.folder == "Acme/Site" && c.protocol == RemoteProtocol::Ssh));
        assert!(cs.iter().any(|c| c.folder == "Acme" && c.username == "admin"));
        assert_eq!(rs2[0].with_inherited(&cs).0.username, "admin");
    }

    #[test]
    fn tree_groups_by_customer_and_folder() {
        let a = RemoteConnection { id: "a".into(), customer: "ACME".into(), folder: "Site A/DB".into(), ..Default::default() };
        let b = RemoteConnection { id: "b".into(), customer: "ACME".into(), ..Default::default() };
        let mut root = Node::default();
        for c in [&a, &b] {
            let mut n = &mut root;
            for p in c.path() {
                n = n.children.entry(p).or_default();
            }
            n.items.push(c);
        }
        let acme = &root.children["ACME"];
        assert_eq!(acme.count(), 2);
        assert_eq!(acme.items.len(), 1);
        assert_eq!(acme.children["Site A"].children["DB"].items[0].id, "a");
    }
}
