//! Cross-pool VM copy (export from one pool, import into another).
//!
//! XenAPI has no "copy to another pool" call, so we do what XenCenter's
//! export/import does, streaming through this machine:
//!
//! 1. a running VM is snapshotted first (export needs a halted VM or a snapshot);
//! 2. `GET /export` on the source pool writes the XVA to a private temp file;
//! 3. `PUT /import` on the destination pool uploads it to the chosen SR;
//! 4. the imported VM is renamed, turned back into a VM (snapshots import as
//!    templates) and optionally gets new MAC addresses / another network;
//! 5. the temporary snapshot and temp file are always removed.
//!
//! The source VM is never modified.

use super::{call_async_wait, execute_call};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Credentials to open a dedicated session (the password never appears in Debug output).
#[derive(Clone)]
pub struct Login {
    pub username: String,
    pub password: String,
    pub allow_untrusted: bool,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Login({}, ***)", self.username)
    }
}

/// Where to reach a connected pool: its JSON-RPC URL and an authenticated session.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub api_url: String,
    pub session: String,
    pub pool_name: String,
    /// When present, the copy logs in with its own session and logs out at the end.
    pub login: Option<Login>,
}

impl Endpoint {
    fn http_base(&self) -> &str {
        self.api_url.trim_end_matches("/jsonrpc").trim_end_matches('/')
    }
}

#[derive(Debug, Clone)]
pub struct CopyRequest {
    pub src: Endpoint,
    pub dst: Endpoint,
    pub vm_ref: String,
    pub vm_name: String,
    pub dst_sr_ref: String,
    /// Reconnect every VIF of the copy to this network (None = keep what import chose)
    pub dst_network_ref: Option<String>,
    /// Give the copy new MAC addresses (avoids duplicates if both VMs run on the same LAN)
    pub new_macs: bool,
    /// Rough size of the XVA, used for the progress bar until the real size is known
    pub estimated_bytes: u64,
    /// Local folder for the temporary XVA
    pub staging_dir: std::path::PathBuf,
    /// Move the VM with storage live migration instead of copying it
    pub live_move: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Migrating,
    Snapshot,
    Export,
    Import,
    Finalizing,
    Done,
    Failed,
    Cancelled,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Preparing => "Preparing",
            Phase::Migrating => "Live migrating to destination pool",
            Phase::Snapshot => "Snapshotting source VM",
            Phase::Export => "Exporting from source pool",
            Phase::Import => "Importing into destination pool",
            Phase::Finalizing => "Finalizing copy",
            Phase::Done => "Completed",
            Phase::Failed => "Failed",
            Phase::Cancelled => "Cancelled",
        }
    }

    pub fn is_finished(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed | Phase::Cancelled)
    }
}

/// Live progress, shared with the UI.
#[derive(Debug)]
pub struct TransferState {
    pub vm_name: String,
    pub src_pool: String,
    pub dst_pool: String,
    pub phase: Phase,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub message: String,
    pub warnings: Vec<String>,
    pub cancel_requested: bool,
    pub started: Instant,
    pub new_vm_ref: Option<String>,
}

impl TransferState {
    pub fn new(req: &CopyRequest) -> Self {
        Self {
            vm_name: req.vm_name.clone(),
            src_pool: req.src.pool_name.clone(),
            dst_pool: req.dst.pool_name.clone(),
            phase: Phase::Preparing,
            bytes_done: 0,
            bytes_total: req.estimated_bytes,
            message: String::new(),
            warnings: Vec::new(),
            cancel_requested: false,
            started: Instant::now(),
            new_vm_ref: None,
        }
    }

    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            0.0
        } else {
            (self.bytes_done as f64 / self.bytes_total as f64).min(1.0) as f32
        }
    }
}

pub type SharedTransfer = Arc<Mutex<TransferState>>;

/// Start the copy on a background thread and return its shared progress.
pub fn start_copy(req: CopyRequest) -> SharedTransfer {
    let state = Arc::new(Mutex::new(TransferState::new(&req)));
    let st = Arc::clone(&state);
    std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_copy(&req, &st)))
            .unwrap_or_else(|_| Err("internal error (panic) during copy".to_string()));
        let mut s = st.lock().unwrap_or_else(|p| p.into_inner());
        match outcome {
            Ok(new_ref) => {
                s.phase = Phase::Done;
                s.message = format!("'{}' copied to pool '{}'", s.vm_name, s.dst_pool);
                s.new_vm_ref = Some(new_ref);
            }
            Err(e) if s.cancel_requested => {
                s.phase = Phase::Cancelled;
                s.message = format!("Cancelled ({})", e);
            }
            Err(e) => {
                s.phase = Phase::Failed;
                s.message = e;
            }
        }
    });
    state
}

/// Removes the temporary XVA file whatever happens.
struct TempFile(std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn set_phase(st: &SharedTransfer, phase: Phase, total: Option<u64>) {
    if let Ok(mut s) = st.lock() {
        s.phase = phase;
        s.bytes_done = 0;
        if let Some(t) = total {
            s.bytes_total = t;
        }
    }
}

fn cancelled(st: &SharedTransfer) -> bool {
    st.lock().map(|s| s.cancel_requested).unwrap_or(false)
}

fn add_bytes(st: &SharedTransfer, n: u64) {
    if let Ok(mut s) = st.lock() {
        s.bytes_done += n;
        if s.bytes_done > s.bytes_total {
            s.bytes_total = s.bytes_done;
        }
    }
}

fn warn(st: &SharedTransfer, w: String) {
    if let Ok(mut s) = st.lock() {
        s.warnings.push(w);
    }
}

fn call(ep: &Endpoint, req: &mut u64, method: &str, mut params: Vec<Value>) -> Result<Value, String> {
    params.insert(0, json!(ep.session));
    *req += 1;
    execute_call(&ep.api_url, method, params, *req).map_err(|e| format!("{} ({}): {}", method, ep.pool_name, e))
}

/// All `OpaqueRef:...` values in a task result (XML-RPC style string).
pub fn extract_refs(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find("OpaqueRef:") {
        let tail = &rest[i + "OpaqueRef:".len()..];
        let len = tail
            .find(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
            .unwrap_or(tail.len());
        if len > 0 {
            let r = format!("OpaqueRef:{}", &tail[..len]);
            if r != "OpaqueRef:NULL" && !out.contains(&r) {
                out.push(r);
            }
        }
        rest = &tail[len..];
    }
    out
}

fn url_escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' => (b as char).to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect()
}

/// Replace the UI session with a dedicated one when credentials are available.
fn open_dedicated(ep: &Endpoint, st: &SharedTransfer) -> (Endpoint, bool) {
    if let Some(l) = &ep.login {
        match super::login_dedicated(&ep.api_url, &l.username, &l.password, l.allow_untrusted) {
            Ok((session, url)) => {
                return (Endpoint { api_url: url, session, pool_name: ep.pool_name.clone(), login: None }, true);
            }
            Err(e) => warn(st, format!("dedicated session on '{}' failed ({}); using the shared one", ep.pool_name, e)),
        }
    }
    (ep.clone(), false)
}

fn run_copy(req: &CopyRequest, st: &SharedTransfer) -> Result<String, String> {
    let (src_ep, src_own) = open_dedicated(&req.src, st);
    let (dst_ep, dst_own) = open_dedicated(&req.dst, st);
    let mut local = req.clone();
    local.src = src_ep;
    local.dst = dst_ep;
    let result = if local.live_move { run_migrate(&local, st) } else { run_copy_inner(&local, st) };
    if src_own {
        super::logout(&local.src.api_url, &local.src.session);
    }
    if dst_own {
        super::logout(&local.dst.api_url, &local.dst.session);
    }
    result
}

/// Cross-pool storage live migration (VM.migrate_send): the VM and its disks
/// MOVE to the destination pool; nothing is staged locally.
fn run_migrate(req: &CopyRequest, st: &SharedTransfer) -> Result<String, String> {
    let mut rq = 1u64;
    let (src, dst) = (&req.src, &req.dst);
    set_phase(st, Phase::Preparing, None);

    // Destination: pool master and its management network.
    let pool = call(dst, &mut rq, "pool.get_all", vec![])?;
    let pool_ref = pool.as_array().and_then(|a| a.first()).and_then(|v| v.as_str()).ok_or("destination pool not found")?.to_string();
    let host = call(dst, &mut rq, "pool.get_master", vec![json!(pool_ref)])?.as_str().unwrap_or("").to_string();
    let mut mgmt_net = String::new();
    for pif in call(dst, &mut rq, "host.get_PIFs", vec![json!(host)])?.as_array().cloned().unwrap_or_default() {
        let rec = call(dst, &mut rq, "PIF.get_record", vec![pif])?;
        if rec.get("management").and_then(|v| v.as_bool()) == Some(true) {
            mgmt_net = rec.get("network").and_then(|v| v.as_str()).unwrap_or("").to_string();
            break;
        }
    }
    if mgmt_net.is_empty() {
        return Err("management network of the destination master not found".into());
    }

    // Disk map: every disk to the chosen SR. Network map: chosen network, else
    // the destination network with the same name, else the management network.
    let mut vdi_map = serde_json::Map::new();
    for vbd in call(src, &mut rq, "VM.get_VBDs", vec![json!(req.vm_ref)])?.as_array().cloned().unwrap_or_default() {
        let rec = call(src, &mut rq, "VBD.get_record", vec![vbd])?;
        let vdi = rec.get("VDI").and_then(|v| v.as_str()).unwrap_or("");
        if rec.get("type").and_then(|v| v.as_str()) == Some("Disk") && vdi.starts_with("OpaqueRef:") && vdi != "OpaqueRef:NULL" {
            vdi_map.insert(vdi.to_string(), json!(req.dst_sr_ref));
        }
    }
    let dst_nets = call(dst, &mut rq, "network.get_all_records", vec![])?;
    let mut vif_map = serde_json::Map::new();
    for vif in call(src, &mut rq, "VM.get_VIFs", vec![json!(req.vm_ref)])?.as_array().cloned().unwrap_or_default() {
        let vif = vif.as_str().unwrap_or("").to_string();
        let target = match &req.dst_network_ref {
            Some(n) => n.clone(),
            None => {
                let net = call(src, &mut rq, "VIF.get_network", vec![json!(vif)])?;
                let name = call(src, &mut rq, "network.get_name_label", vec![net])?.as_str().unwrap_or("").to_string();
                dst_nets
                    .as_object()
                    .and_then(|m| m.iter().find(|(_, r)| r.get("name_label").and_then(|v| v.as_str()) == Some(name.as_str())))
                    .map(|(k, _)| k.clone())
                    .unwrap_or_else(|| mgmt_net.clone())
            }
        };
        vif_map.insert(vif, json!(target));
    }

    // Token from the destination, validation, then the migration itself.
    let token = call(dst, &mut rq, "host.migrate_receive", vec![json!(host), json!(mgmt_net), json!({})])?;
    let live = call(src, &mut rq, "VM.get_power_state", vec![json!(req.vm_ref)])?.as_str() == Some("Running");
    let args = vec![json!(req.vm_ref), token, json!(live), Value::Object(vdi_map), Value::Object(vif_map), json!({})];
    let mut check = args.clone();
    check.insert(0, json!(src.session));
    rq += 1;
    execute_call(&src.api_url, "VM.assert_can_migrate", check, rq).map_err(|e| format!("migration not possible: {}", e))?;

    set_phase(st, Phase::Migrating, Some(100));
    let mut full = vec![json!(src.session)];
    full.extend(args);
    rq += 1;
    let task = execute_call(&src.api_url, "Async.VM.migrate_send", full, rq)?.as_str().unwrap_or("").to_string();
    let deadline = Instant::now() + Duration::from_secs(12 * 3600);
    let result = loop {
        if cancelled(st) {
            let _ = call(src, &mut rq, "task.cancel", vec![json!(task)]);
            break Err("cancelled by user (XAPI rolls the migration back)".to_string());
        }
        let status = call(src, &mut rq, "task.get_status", vec![json!(task)])?;
        match status.as_str().unwrap_or("") {
            "success" => {
                let r = call(src, &mut rq, "task.get_result", vec![json!(task)]).map(|v| v.as_str().unwrap_or("").to_string()).unwrap_or_default();
                break Ok(extract_refs(&r).into_iter().next().unwrap_or_default());
            }
            "failure" | "cancelled" => {
                let info = call(src, &mut rq, "task.get_error_info", vec![json!(task)]).map(|v| v.to_string()).unwrap_or_default();
                break Err(format!("migration failed: {}", info));
            }
            _ if Instant::now() > deadline => break Err("migration still running after 12 h".into()),
            _ => {
                if let Ok(p) = call(src, &mut rq, "task.get_progress", vec![json!(task)]) {
                    if let (Some(f), Ok(mut s)) = (p.as_f64(), st.lock()) {
                        s.bytes_total = 100;
                        s.bytes_done = (f * 100.0) as u64;
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    };
    let _ = call(src, &mut rq, "task.destroy", vec![json!(task)]);
    result
}

fn run_copy_inner(req: &CopyRequest, st: &SharedTransfer) -> Result<String, String> {
    let mut rq = 1u64;
    let src = &req.src;
    // The XVA must fit on the staging disk, with a 5% margin.
    let dir = req.staging_dir.clone();
    let _ = std::fs::create_dir_all(&dir);
    if let Some(free) = free_space(&dir) {
        let need = req.estimated_bytes + req.estimated_bytes / 20;
        if free < need {
            return Err(format!(
                "not enough space in {:?}: {} MB free, about {} MB needed",
                dir,
                free / 1_048_576,
                need / 1_048_576
            ));
        }
    }

    // 1. Halted VMs are exported directly, anything else through a snapshot.
    let power = call(src, &mut rq, "VM.get_power_state", vec![json!(req.vm_ref)])?;
    let mut snapshot: Option<String> = None;
    if power.as_str() != Some("Halted") {
        set_phase(st, Phase::Snapshot, None);
        let name = format!("{} (inXpire cross-pool copy)", req.vm_name);
        let res = super::call_async_wait_cancellable(
            &src.api_url,
            &src.session,
            &mut rq,
            "Async.VM.snapshot",
            vec![json!(req.vm_ref), json!(name)],
            1800,
            &|| cancelled(st),
        )
            .map_err(|e| format!("snapshot failed: {}", e))?;
        snapshot = Some(
            extract_refs(&res)
                .into_iter()
                .next()
                .ok_or_else(|| format!("snapshot returned no reference: {}", res))?,
        );
    }
    let export_ref = snapshot.clone().unwrap_or_else(|| req.vm_ref.clone());

    let result = (|| {
        let tmp = TempFile(temp_xva_path(&req.staging_dir));
        export_to_file(req, st, &mut rq, &export_ref, &tmp.0)?;
        if cancelled(st) {
            return Err("cancelled by user".into());
        }
        let imported = import_from_file(req, st, &mut rq, &tmp.0)?;
        drop(tmp);
        set_phase(st, Phase::Finalizing, None);
        finalize_imported(req, st, &mut rq, &imported)
    })();

    // 5. Always remove the temporary snapshot (and its disks) from the source pool.
    if let Some(snap) = snapshot {
        if let Err(e) = destroy_snapshot(src, &mut rq, &snap) {
            warn(st, format!("temporary snapshot not removed from '{}': {}", src.pool_name, e));
        }
    }
    result
}

/// Free bytes on the filesystem holding `path` (None if unknown).
pub fn free_space(path: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: valid NUL-terminated path and a zeroed out-struct of the right type.
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free: u64 = 0;
        // SAFETY: NUL-terminated wide path; only the first out-pointer is used.
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
        };
        if ok == 0 { None } else { Some(free) }
    }
}

/// Where XVA files are staged: a private folder in the user's profile, not the
/// OS temp dir (often a RAM-backed tmpfs on Linux, too small for VM disks).
pub fn staging_dir() -> std::path::PathBuf {
    let dir = std::env::var_os("INXPIRE_XCP_STAGING")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| crate::config::AppConfig::config_dir().join("staging"));
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    dir
}

fn temp_xva_path(dir: &std::path::Path) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dir.join(format!("inxpire-xcp-{}-{}.xva", std::process::id(), nanos))
}

fn create_private(path: &std::path::Path) -> Result<std::fs::File, String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).map_err(|e| format!("cannot create temp file {:?}: {}", path, e))
}

/// Wait for a task created with `task.create` and used as `task_id` of an HTTP handler.
fn wait_task(ep: &Endpoint, rq: &mut u64, task: &str, timeout: Duration, st: &SharedTransfer) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled(st) {
            let _ = call(ep, rq, "task.cancel", vec![json!(task)]);
            return Err("cancelled by user".into());
        }
        let status = call(ep, rq, "task.get_status", vec![json!(task)])?;
        match status.as_str().unwrap_or("") {
            "success" => {
                return call(ep, rq, "task.get_result", vec![json!(task)]).map(|v| v.as_str().unwrap_or("").to_string());
            }
            "failure" | "cancelled" => {
                let info = call(ep, rq, "task.get_error_info", vec![json!(task)]).map(|v| v.to_string()).unwrap_or_default();
                return Err(format!("task failed on '{}': {}", ep.pool_name, info));
            }
            _ if Instant::now() > deadline => return Err("timed out waiting for task".into()),
            _ => std::thread::sleep(Duration::from_millis(500)),
        }
    }
}

fn export_to_file(req: &CopyRequest, st: &SharedTransfer, rq: &mut u64, export_ref: &str, path: &std::path::Path) -> Result<(), String> {
    set_phase(st, Phase::Export, Some(req.estimated_bytes.max(1)));
    let src = &req.src;
    let task = call(src, rq, "task.create", vec![json!("inXpire export"), json!(format!("Cross-pool copy of {}", req.vm_name))])?
        .as_str()
        .unwrap_or("")
        .to_string();
    let url = format!(
        "{}/export?session_id={}&ref={}&task_id={}&use_compression=false",
        src.http_base(),
        url_escape(&src.session),
        url_escape(export_ref),
        url_escape(&task)
    );
    let outcome = (|| {
        let (mut stream, body) = http_get(&url)?;
        let mut file = create_private(path)?;
        if let Some(len) = body.content_length {
            if let Ok(mut s) = st.lock() {
                s.bytes_total = len;
            }
        }
        let mut reader: Box<dyn Read> = if body.chunked {
            Box::new(ChunkedReader::new(&mut stream))
        } else if let Some(len) = body.content_length {
            Box::new((&mut stream).take(len))
        } else {
            Box::new(&mut stream)
        };
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if cancelled(st) {
                return Err("cancelled by user".to_string());
            }
            let n = reader.read(&mut buf).map_err(|e| format!("export stream: {}", e))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| format!("writing temp file (disk full?): {}", e))?;
            add_bytes(st, n as u64);
        }
        file.sync_all().map_err(|e| e.to_string())?;
        if let Some(len) = body.content_length {
            let written = file.metadata().map(|m| m.len()).unwrap_or(0);
            if written != len {
                return Err(format!("export truncated: {} of {} bytes", written, len));
            }
        }
        Ok(())
    })();
    // The task tells whether the export really completed (a truncated stream looks like EOF).
    let task_result = if outcome.is_ok() {
        wait_task(src, rq, &task, Duration::from_secs(300), st).map(|_| ())
    } else {
        let _ = call(src, rq, "task.cancel", vec![json!(task)]);
        Ok(())
    };
    let _ = call(src, rq, "task.destroy", vec![json!(task)]);
    outcome?;
    task_result.map_err(|e| format!("export failed: {}", e))
}

fn import_from_file(req: &CopyRequest, st: &SharedTransfer, rq: &mut u64, path: &std::path::Path) -> Result<Vec<String>, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    set_phase(st, Phase::Import, Some(size.max(1)));
    let dst = &req.dst;
    let task = call(dst, rq, "task.create", vec![json!("inXpire import"), json!(format!("Cross-pool copy of {}", req.vm_name))])?
        .as_str()
        .unwrap_or("")
        .to_string();
    let mut url = format!(
        "{}/import?session_id={}&sr_id={}&task_id={}",
        dst.http_base(),
        url_escape(&dst.session),
        url_escape(&req.dst_sr_ref),
        url_escape(&task)
    );
    let outcome = (|| {
        // The master may redirect the upload to the host that owns a local SR.
        for _ in 0..3 {
            match http_put_file(&url, path, size, st)? {
                PutResult::Done => return wait_task(dst, rq, &task, Duration::from_secs(12 * 3600), st),
                PutResult::Redirect(loc) => {
                    if !crate::net::is_valid_redirect_url(&loc) {
                        return Err(format!("refusing unsafe redirect: {}", loc));
                    }
                    url = loc;
                    if let Ok(mut s) = st.lock() {
                        s.bytes_done = 0;
                    }
                }
            }
        }
        Err("too many redirects during import".to_string())
    })();
    if outcome.is_err() {
        // Stop a server-side import that may still be running, so no half copy is left behind.
        let _ = call(dst, rq, "task.cancel", vec![json!(task)]);
    }
    let _ = call(dst, rq, "task.destroy", vec![json!(task)]);
    let result = outcome.map_err(|e| format!("import failed: {}", e))?;
    let refs = extract_refs(&result);
    if refs.is_empty() {
        return Err(format!("import returned no VM: {}", result));
    }
    Ok(refs)
}

/// Turn the imported object(s) into a normal VM named like the source.
fn finalize_imported(req: &CopyRequest, st: &SharedTransfer, rq: &mut u64, imported: &[String]) -> Result<String, String> {
    let dst = &req.dst;
    // The import result lists the VM first; skip anything that is not a VM.
    let vm = imported
        .iter()
        .find(|r| call(dst, rq, "VM.get_uuid", vec![json!(r)]).is_ok())
        .cloned()
        .ok_or_else(|| "import created no VM".to_string())?;
    call(dst, rq, "VM.set_is_a_template", vec![json!(vm), json!(false)])
        .map_err(|e| format!("the copy was imported but is still a template: {}", e))?;
    if let Err(e) = call(dst, rq, "VM.set_name_label", vec![json!(vm), json!(req.vm_name)]) {
        warn(st, e);
    }

    if req.new_macs || req.dst_network_ref.is_some() {
        let vifs = call(dst, rq, "VM.get_VIFs", vec![json!(vm)])?;
        for vif in vifs.as_array().cloned().unwrap_or_default() {
            let vif = vif.as_str().unwrap_or("").to_string();
            if let Err(e) = recreate_vif(dst, rq, &vm, &vif, req) {
                warn(st, format!("network interface {}: {}", vif, e));
            }
        }
    }
    Ok(vm)
}

fn recreate_vif(dst: &Endpoint, rq: &mut u64, vm: &str, vif: &str, req: &CopyRequest) -> Result<(), String> {
    let rec = call(dst, rq, "VIF.get_record", vec![json!(vif)])?;
    let network = req
        .dst_network_ref
        .clone()
        .unwrap_or_else(|| rec.get("network").and_then(|v| v.as_str()).unwrap_or("").to_string());
    let mac = if req.new_macs { String::new() } else { rec.get("MAC").and_then(|v| v.as_str()).unwrap_or("").to_string() };
    let new_rec = vif_create_record(&rec, vm, &network, &mac);
    call(dst, rq, "VIF.destroy", vec![json!(vif)])?;
    if let Err(e) = call(dst, rq, "VIF.create", vec![new_rec]) {
        // Put the original interface back rather than leave the copy without network.
        let orig_net = rec.get("network").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let orig_mac = rec.get("MAC").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let restored = call(dst, rq, "VIF.create", vec![vif_create_record(&rec, vm, &orig_net, &orig_mac)]).is_ok();
        return Err(format!("{}{}", e, if restored { " (original interface restored)" } else { " (interface removed!)" }));
    }
    Ok(())
}

/// Writable VIF fields copied from the original record, so port locking,
/// allowed IPs, QoS and other_config survive the re-creation. Only the network
/// and the MAC (empty = generated by XAPI) change.
pub(crate) fn vif_create_record(rec: &Value, vm: &str, network: &str, mac: &str) -> Value {
    let mut out = serde_json::Map::new();
    let defaults: [(&str, Value); 8] = [
        ("device", json!("0")),
        ("MTU", json!("1500")),
        ("other_config", json!({})),
        ("qos_algorithm_type", json!("")),
        ("qos_algorithm_params", json!({})),
        ("locking_mode", json!("network_default")),
        ("ipv4_allowed", json!([])),
        ("ipv6_allowed", json!([])),
    ];
    for (k, d) in defaults {
        out.insert(k.to_string(), rec.get(k).cloned().unwrap_or(d));
    }
    out.insert("VM".into(), json!(vm));
    out.insert("network".into(), json!(network));
    out.insert("MAC".into(), json!(mac));
    Value::Object(out)
}

/// Remove the temporary snapshot and ONLY its own snapshot disks.
fn destroy_snapshot(src: &Endpoint, rq: &mut u64, snap: &str) -> Result<(), String> {
    let mut disks = Vec::new();
    let vbds = call(src, rq, "VM.get_VBDs", vec![json!(snap)])?;
    for vbd in vbds.as_array().cloned().unwrap_or_default() {
        let rec = call(src, rq, "VBD.get_record", vec![vbd])?;
        let vdi = rec.get("VDI").and_then(|v| v.as_str()).unwrap_or("");
        if rec.get("type").and_then(|v| v.as_str()) != Some("Disk") || !vdi.starts_with("OpaqueRef:") || vdi == "OpaqueRef:NULL" {
            continue;
        }
        // Never touch a live disk of the source VM.
        let is_snap = call(src, rq, "VDI.get_is_a_snapshot", vec![json!(vdi)]).ok().and_then(|v| v.as_bool()).unwrap_or(false);
        if is_snap {
            disks.push(vdi.to_string());
        }
    }
    let mut errors = Vec::new();
    // Destroys can be slow on busy SRs: run them as tasks instead of 25 s calls.
    if let Err(e) = call_async_wait(&src.api_url, &src.session, rq, "Async.VM.destroy", vec![json!(snap)], 600) {
        errors.push(e);
    }
    for vdi in disks {
        if let Err(e) = call_async_wait(&src.api_url, &src.session, rq, "Async.VDI.destroy", vec![json!(vdi)], 600) {
            errors.push(e);
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

// ---------------------------------------------------------------------------
// Minimal streaming HTTP (bodies are far too large for net::post_json)
// ---------------------------------------------------------------------------

pub(crate) struct BodyInfo {
    pub content_length: Option<u64>,
    pub chunked: bool,
}

fn request_head(method: &str, u: &crate::net::ParsedUrl, extra: &str) -> String {
    let host = if u.host.contains(':') { format!("[{}]", u.host) } else { u.host.clone() };
    format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: inxpire-xcp-control\r\nConnection: close\r\n{}\r\n",
        method, u.path, host, extra
    )
}

pub(crate) fn http_get(url: &str) -> Result<(Box<dyn crate::net::ReadWrite>, BodyInfo), String> {
    let mut url = url.to_string();
    for _ in 0..3 {
        let (mut s, u) = crate::net::connect_url(&url, Duration::from_secs(300))?;
        s.write_all(request_head("GET", &u, "").as_bytes()).map_err(|e| e.to_string())?;
        let head = crate::net::read_http_head(&mut s)?;
        match head.status {
            200 => {
                let chunked = head.header("transfer-encoding").map(|v| v.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
                let content_length = head.header("content-length").and_then(|v| v.parse().ok());
                return Ok((s, BodyInfo { content_length, chunked }));
            }
            301 | 302 | 307 => {
                let loc = head.header("location").ok_or("redirect without Location")?.to_string();
                if !crate::net::is_valid_redirect_url(&loc) {
                    return Err(format!("refusing unsafe redirect: {}", loc));
                }
                url = loc;
            }
            code => return Err(format!("export HTTP {}", code)),
        }
    }
    Err("too many redirects during export".into())
}

enum PutResult {
    Done,
    Redirect(String),
}

fn http_put_file(url: &str, path: &std::path::Path, size: u64, st: &SharedTransfer) -> Result<PutResult, String> {
    // XAPI answers only once the import is processed: allow a long silence after the upload.
    let (mut s, u) = crate::net::connect_url(url, Duration::from_secs(6 * 3600))?;
    let extra = format!("Content-Length: {}\r\nContent-Type: application/octet-stream\r\n", size);
    s.write_all(request_head("PUT", &u, &extra).as_bytes()).map_err(|e| e.to_string())?;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 20];
    let mut write_error = None;
    loop {
        if cancelled(st) {
            return Err("cancelled by user".into());
        }
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if let Err(e) = s.write_all(&buf[..n]) {
            // The server may have answered early (redirect / error): read it below.
            write_error = Some(e.to_string());
            break;
        }
        add_bytes(st, n as u64);
    }
    let _ = s.flush();
    match crate::net::read_http_head(&mut s) {
        Ok(h) if h.status == 200 => {
            if let Some(e) = write_error {
                return Err(format!("upload interrupted: {}", e));
            }
            Ok(PutResult::Done)
        }
        Ok(h) if matches!(h.status, 301 | 302 | 307) => {
            Ok(PutResult::Redirect(h.header("location").ok_or("redirect without Location")?.to_string()))
        }
        Ok(h) => Err(format!("import HTTP {}", h.status)),
        Err(e) => match write_error {
            Some(w) => Err(format!("upload failed: {}", w)),
            // Body fully sent but no readable answer: the import task is authoritative.
            None => {
                let _ = e;
                Ok(PutResult::Done)
            }
        },
    }
}

/// Decoder for `Transfer-Encoding: chunked` bodies.
pub(crate) struct ChunkedReader<R: Read> {
    inner: R,
    remaining: u64,
    finished: bool,
}

impl<R: Read> ChunkedReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self { inner, remaining: 0, finished: false }
    }

    fn read_line(&mut self) -> std::io::Result<String> {
        let mut line = Vec::new();
        let mut b = [0u8; 1];
        loop {
            if self.inner.read(&mut b)? == 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "truncated chunked body"));
            }
            if b[0] == b'\n' {
                break;
            }
            if b[0] != b'\r' {
                line.push(b[0]);
            }
            if line.len() > 1024 {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "chunk header too long"));
            }
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }
}

impl<R: Read> Read for ChunkedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.finished {
            return Ok(0);
        }
        if self.remaining == 0 {
            let line = self.read_line()?;
            let size_str = line.split(';').next().unwrap_or("").trim();
            self.remaining = u64::from_str_radix(size_str, 16)
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "bad chunk size"))?;
            if self.remaining == 0 {
                self.finished = true;
                return Ok(0);
            }
        }
        let want = buf.len().min(self.remaining as usize);
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "truncated chunk"));
        }
        self.remaining -= n as u64;
        if self.remaining == 0 {
            self.read_line()?; // CRLF after the chunk data
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_refs() {
        let r = "<value><array><data><value>OpaqueRef:1a2b-3c</value><value>OpaqueRef:NULL</value></data></array></value>";
        assert_eq!(extract_refs(r), vec!["OpaqueRef:1a2b-3c".to_string()]);
        assert!(extract_refs("nothing").is_empty());
        assert_eq!(extract_refs("OpaqueRef:ab OpaqueRef:ab").len(), 1);
    }

    #[test]
    fn test_vif_create_record_keeps_security_fields() {
        let rec = json!({"device": "1", "MTU": "9000", "locking_mode": "locked",
            "ipv4_allowed": ["10.0.0.5"], "other_config": {"k": "v"}, "MAC": "aa:bb", "network": "OpaqueRef:old"});
        let r = vif_create_record(&rec, "OpaqueRef:vm", "OpaqueRef:new", "");
        assert_eq!(r["locking_mode"], "locked");
        assert_eq!(r["ipv4_allowed"], json!(["10.0.0.5"]));
        assert_eq!(r["MTU"], "9000");
        assert_eq!(r["network"], "OpaqueRef:new");
        assert_eq!(r["MAC"], "");
        assert_eq!(r["ipv6_allowed"], json!([]));
    }

    #[test]
    fn test_url_escape() {
        assert_eq!(url_escape("OpaqueRef:ab-12"), "OpaqueRef:ab-12");
        assert_eq!(url_escape("a b&c"), "a%20b%26c");
    }

    #[test]
    fn test_chunked_reader() {
        let data = b"5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\n\r\n";
        let mut r = ChunkedReader::new(&data[..]);
        let mut out = String::new();
        r.read_to_string(&mut out).unwrap();
        assert_eq!(out, "hello world");
    }

    #[test]
    fn test_chunked_truncated() {
        let data = b"5\r\nhel";
        let mut r = ChunkedReader::new(&data[..]);
        let mut out = Vec::new();
        assert!(r.read_to_end(&mut out).is_err());
    }

    #[test]
    fn test_phase_labels() {
        assert!(Phase::Done.is_finished());
        assert!(!Phase::Export.is_finished());
        assert_eq!(Phase::Import.label(), "Importing into destination pool");
    }
}
