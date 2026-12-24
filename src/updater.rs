//! Self-update from the GitHub releases of the public repository.
//!
//! At start (and from Help → Check for Updates) the latest release is read from the
//! GitHub API. When it is newer, the package for this platform is downloaded, its
//! SHA-256 is checked against the release's `SHA256SUMS.txt`, and it is installed
//! where the platform allows it:
//! - Linux, installed from the .deb: `pkexec apt-get install` (the system asks for the password);
//! - Windows: the portable .exe replaces itself (the running file is renamed first);
//! - macOS: the .app bundle is replaced from the .dmg (mounted with `diskutil image attach`).
//! The new version runs after a restart. Elsewhere the user gets the download link.
//!
//! Integrity: `SHA256SUMS.txt` must carry a valid Ed25519 signature
//! (`SHA256SUMS.txt.sig`, raw 64 bytes) by the release key whose public half is
//! [`UPDATE_PUBLIC_KEY`], and must list the .deb of the release's own version
//! (so an old signed manifest cannot be replayed under a newer tag). Packages are
//! staged in a private 0700 folder of the configuration directory, under names
//! checked to be plain file names, and created with `create_new`.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const REPO: &str = "cybercecco/hypervisor-control";
const USER_AGENT: &str = "inxpire-hypervisor-control-updater";
const MAX_DOWNLOAD: usize = 200 * 1024 * 1024;
/// Ed25519 public key of the release signing key (its private half stays with the maintainer).
pub const UPDATE_PUBLIC_KEY: [u8; 32] = hex32("585509eb9b899b4d8e1dd2dc1f371261cf8641c21a52aa14996110a754d4d833");

const fn hex32(s: &str) -> [u8; 32] {
    const fn nib(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("bad hex"),
        }
    }
    let b = s.as_bytes();
    assert!(b.len() == 64);
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (nib(b[2 * i]) << 4) | nib(b[2 * i + 1]);
        i += 1;
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Release page
    pub page: String,
    /// (file name, download URL) of the package for this platform
    pub asset: Option<(String, String)>,
    pub sums_url: Option<String>,
    /// Signature of SHA256SUMS.txt
    pub sig_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading(String),
    /// Installed; the new version runs after a restart
    Installed(String),
    /// Newer version found but it cannot be installed from here (why)
    Manual(Release, String),
    Failed(String),
}

pub type Shared = Arc<Mutex<UpdateState>>;

/// True when version `a` is newer than `b` ("0.9.16" > "0.9.15"; a leading "v" is ignored).
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (x, y) = (parse(a), parse(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p > q;
        }
    }
    false
}

/// Check in the background; install a newer version when `install` is true.
pub fn spawn_check(shared: Shared, install: bool) {
    if matches!(*lock(&shared), UpdateState::Checking | UpdateState::Downloading(_)) {
        return;
    }
    *lock(&shared) = UpdateState::Checking;
    std::thread::spawn(move || {
        let result = run(&shared, install);
        *lock(&shared) = result;
    });
}

fn lock(s: &Shared) -> std::sync::MutexGuard<'_, UpdateState> {
    s.lock().unwrap_or_else(|p| p.into_inner())
}

fn run(shared: &Shared, install: bool) -> UpdateState {
    let rel = match latest() {
        Ok(r) => r,
        Err(e) => return UpdateState::Failed(format!("update check failed: {}", e)),
    };
    if !newer(&rel.version, env!("CARGO_PKG_VERSION")) {
        return UpdateState::UpToDate;
    }
    let Some((name, url)) = rel.asset.clone() else {
        return UpdateState::Manual(rel, "no package for this platform in the release".into());
    };
    if let Err(why) = can_install() {
        return UpdateState::Manual(rel, why);
    }
    if !install {
        return UpdateState::Manual(rel, "automatic installation is off".into());
    }
    *lock(shared) = UpdateState::Downloading(rel.version.clone());
    let bytes = match download_verified(&name, &url, &rel) {
        Ok(b) => b,
        Err(e) => return UpdateState::Manual(rel, format!("download failed: {}", e)),
    };
    match install_package(&name, &bytes) {
        Ok(()) => UpdateState::Installed(rel.version),
        Err(e) => UpdateState::Manual(rel, format!("installation failed: {}", e)),
    }
}

/// Latest published release of the public repository.
fn latest() -> Result<Release, String> {
    let body = http_get(&format!("https://api.github.com/repos/{}/releases/latest", REPO), 4 * 1024 * 1024)?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| format!("bad answer from GitHub: {}", e))?;
    parse_release(&v)
}

fn parse_release(v: &serde_json::Value) -> Result<Release, String> {
    let tag = v.get("tag_name").and_then(|t| t.as_str()).ok_or("release without a tag")?;
    let assets: Vec<(String, String)> = v
        .get("assets")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((x.get("name")?.as_str()?.to_string(), x.get("browser_download_url")?.as_str()?.to_string())))
                // Names end up as file names: anything but a plain name is ignored
                .filter(|(n, _)| safe_file_name(n))
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        page: v.get("html_url").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
        asset: assets.iter().find(|(n, _)| platform_asset(n)).cloned(),
        sums_url: assets.iter().find(|(n, _)| n == "SHA256SUMS.txt").map(|(_, u)| u.clone()),
        sig_url: assets.iter().find(|(n, _)| n == "SHA256SUMS.txt.sig").map(|(_, u)| u.clone()),
    })
}

/// A plain file name: one path segment, no separators, no `..`, no control characters.
pub fn safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(|c| c.is_control())
        && Path::new(name).file_name().map(|f| f == std::ffi::OsStr::new(name)).unwrap_or(false)
}

/// Check the release signature of the raw `SHA256SUMS.txt` bytes.
pub fn verify_manifest(sums: &[u8], sig: &[u8], public_key: &[u8; 32]) -> Result<(), String> {
    if sig.len() != 64 {
        return Err("the update signature is malformed".into());
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_key)
        .verify(sums, sig)
        .map_err(|_| "the update signature does not match: refusing the update".to_string())
}

/// The release file meant for this platform.
fn platform_asset(name: &str) -> bool {
    if cfg!(target_os = "windows") {
        name.ends_with(".exe")
    } else if cfg!(target_os = "macos") {
        name.ends_with(".dmg")
    } else {
        name.ends_with("_amd64.deb") && cfg!(target_arch = "x86_64")
    }
}

/// Expected SHA-256 of `name` in a SHA256SUMS.txt file.
fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (h, n) = (it.next()?, it.next()?);
        (n.trim_start_matches('*') == name).then(|| h.to_ascii_lowercase())
    })
}

fn download_verified(name: &str, url: &str, rel: &Release) -> Result<Vec<u8>, String> {
    let sums_url = rel.sums_url.as_deref().ok_or("the release has no SHA256SUMS.txt")?;
    let sig_url = rel.sig_url.as_deref().ok_or("the release is not signed (no SHA256SUMS.txt.sig)")?;
    let raw = http_get(sums_url, 64 * 1024)?;
    let sig = http_get(sig_url, 1024)?;
    verify_manifest(&raw, &sig, &UPDATE_PUBLIC_KEY)?;
    let sums = String::from_utf8_lossy(&raw).to_string();
    // The signed manifest must belong to this release, not an older one replayed
    let deb = format!("inxpire-xcp-control_{}_amd64.deb", rel.version);
    if expected_sum(&sums, &deb).is_none() {
        return Err(format!("the signed checksum list is not the one of version {}", rel.version));
    }
    let want = expected_sum(&sums, name).ok_or_else(|| format!("{} is not listed in SHA256SUMS.txt", name))?;
    let bytes = http_get(url, MAX_DOWNLOAD)?;
    let got = Sha256::digest(&bytes).iter().map(|b| format!("{:02x}", b)).collect::<String>();
    if got != want {
        return Err(format!("checksum mismatch for {} (expected {}, got {})", name, want, got));
    }
    Ok(bytes)
}

// ---------------------------------------------------------------- platform installs

const DEB_BINARY: &str = "/usr/bin/inxpire-xcp-control";

/// Whether this copy can update itself (Err: why not).
fn can_install() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(target_os = "linux") {
        if exe != Path::new(DEB_BINARY) {
            return Err("this copy was not installed from the .deb package".into());
        }
        if which("pkexec").is_none() {
            return Err("pkexec is not available to install the package".into());
        }
        Ok(())
    } else if cfg!(target_os = "macos") {
        let bundle = mac_bundle(&exe).ok_or("not running from an .app bundle")?;
        writable_dir(bundle.parent().ok_or("bundle without a folder")?)
    } else {
        writable_dir(exe.parent().ok_or("executable without a folder")?)
    }
}

fn which(cmd: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join(cmd)).find(|p| p.is_file())
}

fn writable_dir(dir: &Path) -> Result<(), String> {
    let probe = dir.join(".inxpire-update-probe");
    std::fs::write(&probe, b"").map_err(|_| format!("{} is not writable", dir.display()))?;
    let _ = std::fs::remove_file(probe);
    Ok(())
}

/// `/Applications/X.app` from `/Applications/X.app/Contents/MacOS/bin`.
fn mac_bundle(exe: &Path) -> Option<PathBuf> {
    let b = exe.parent()?.parent()?.parent()?;
    (b.extension()? == "app").then(|| b.to_path_buf())
}

/// Private folder (0700) for downloaded packages, in the configuration directory.
fn staging_dir() -> Result<PathBuf, String> {
    let dir = crate::config::AppConfig::config_dir().join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Also when it already existed
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

/// New file (never an existing one or a link) with `bytes`, 0600, in `dir`;
/// the name is unique and ends with `name`.
fn stage_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if !safe_file_name(name) {
        return Err(format!("unsafe package name {:?}", name));
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = dir.join(format!("{}-{}-{}", std::process::id(), nanos, name));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&path).map_err(|e| format!("{}: {}", path.display(), e))?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    f.sync_all().ok();
    Ok(path)
}

fn install_package(name: &str, bytes: &[u8]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(target_os = "linux") {
        // apt may note that the _apt user cannot read this private folder and
        // install without its sandbox: expected, not an error.
        let deb = stage_file(&staging_dir()?, name, bytes)?;
        let st = std::process::Command::new("pkexec")
            .args(["apt-get", "install", "-y"])
            .arg(&deb)
            .status()
            .map_err(|e| format!("pkexec: {}", e))?;
        let _ = std::fs::remove_file(&deb);
        if st.success() {
            Ok(())
        } else {
            Err(format!("apt-get ended with {} (password prompt cancelled?)", st))
        }
    } else if cfg!(target_os = "macos") {
        install_mac(&exe, name, bytes)
    } else {
        // Windows: a running .exe can be renamed but not overwritten
        let new = exe.with_extension("exe.new");
        let old = exe.with_extension("exe.old");
        std::fs::write(&new, bytes).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old).map_err(|e| format!("renaming the running program: {}", e))?;
        if let Err(e) = std::fs::rename(&new, &exe) {
            let _ = std::fs::rename(&old, &exe);
            return Err(format!("putting the new program in place: {}", e));
        }
        Ok(())
    }
}

fn install_mac(exe: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let bundle = mac_bundle(exe).ok_or("not running from an .app bundle")?;
    let dir = bundle.parent().ok_or("bundle without a folder")?.to_path_buf();
    // Everything inside the private 0700 staging folder, in a folder of its own
    let base = staging_dir()?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = base.join(format!("mac-{}-{}", std::process::id(), nanos));
    std::fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    let dmg = stage_file(&tmp, name, bytes)?;
    let mnt = tmp.join("mnt");
    let run = |cmd: &str, args: &[&std::ffi::OsStr]| -> Result<(), String> {
        let st = std::process::Command::new(cmd).args(args).status().map_err(|e| format!("{}: {}", cmd, e))?;
        if st.success() { Ok(()) } else { Err(format!("{} ended with {}", cmd, st)) }
    };
    // `diskutil image` (recent macOS); `hdiutil attach` (deprecated there) on older systems without it
    std::fs::create_dir(&mnt).map_err(|e| e.to_string())?;
    run(
        "diskutil",
        &["image".as_ref(), "attach".as_ref(), "--readOnly".as_ref(), "--nobrowse".as_ref(), "--mountPoint".as_ref(), mnt.as_os_str(), dmg.as_os_str()],
    )
    .or_else(|_| run("hdiutil", &["attach".as_ref(), "-nobrowse".as_ref(), "-readonly".as_ref(), "-mountpoint".as_ref(), mnt.as_os_str(), dmg.as_os_str()]))?;
    let result = (|| {
        let app = std::fs::read_dir(&mnt)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.extension().map(|x| x == "app").unwrap_or(false))
            .ok_or("no .app in the disk image")?;
        let staged = dir.join(format!(".{}.new", app.file_name().unwrap_or_default().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&staged);
        run("ditto", &[app.as_os_str(), staged.as_os_str()])?;
        let old = dir.join(format!(".{}.old", bundle.file_name().unwrap_or_default().to_string_lossy()));
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(&bundle, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&staged, &bundle) {
            let _ = std::fs::rename(&old, &bundle);
            return Err(e.to_string());
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = run("diskutil", &["eject".as_ref(), mnt.as_os_str()]).or_else(|_| run("hdiutil", &["detach".as_ref(), mnt.as_os_str()]));
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// Remove what a previous Windows update left behind.
pub fn cleanup_previous() {
    if cfg!(target_os = "windows") {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::fs::remove_file(exe.with_extension("exe.old"));
        }
    }
}

/// Start the installed (new) version and quit this one.
pub fn restart() {
    let exe = std::env::current_exe().ok();
    let spawned = if cfg!(target_os = "macos") {
        exe.as_deref().and_then(mac_bundle).map(|b| std::process::Command::new("open").arg("-n").arg(b).spawn().is_ok())
    } else if cfg!(target_os = "linux") {
        Some(std::process::Command::new(DEB_BINARY).spawn().is_ok())
    } else {
        exe.map(|e| std::process::Command::new(e).spawn().is_ok())
    };
    if spawned == Some(true) {
        std::process::exit(0);
    }
}

// ---------------------------------------------------------------- HTTPS GET

/// Where an HTTPS address redirects to (not followed).
pub(crate) fn redirect_of(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("refusing a non-HTTPS URL".into());
    }
    let (mut s, u) = crate::net::connect_url(url, Duration::from_secs(60))?;
    let req = format!("GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nConnection: close\r\n\r\n", u.path, u.host, USER_AGENT);
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let head = crate::net::read_http_head(&mut s)?;
    head.header("location").map(str::to_string).ok_or_else(|| format!("HTTP {} from {}: no redirect", head.status, u.host))
}

/// GET over HTTPS (system certificate store), following redirects, up to `max` bytes.
pub(crate) fn http_get(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let mut url = url.to_string();
    for _ in 0..6 {
        if !url.starts_with("https://") {
            return Err("refusing a non-HTTPS URL".into());
        }
        let (mut s, u) = crate::net::connect_url(&url, Duration::from_secs(60))?;
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: application/vnd.github+json, application/octet-stream, */*\r\nConnection: close\r\n\r\n",
            u.path, u.host, USER_AGENT
        );
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let head = crate::net::read_http_head(&mut s)?;
        match head.status {
            200 => {}
            301 | 302 | 303 | 307 | 308 => {
                url = head.header("location").ok_or("redirect without a location")?.to_string();
                continue;
            }
            code => return Err(format!("HTTP {} from {}", code, u.host)),
        }
        let chunked = head.header("transfer-encoding").map(|t| t.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
        let mut raw = Vec::new();
        s.take(max as u64 + 1).read_to_end(&mut raw).map_err(|e| e.to_string())?;
        if raw.len() > max {
            return Err("download too large".into());
        }
        return if chunked { dechunk(&raw) } else { Ok(raw) };
    }
    Err("too many redirects".into())
}

use crate::net::dechunk;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(newer("0.9.16", "0.9.15"));
        assert!(newer("v1.0.0", "0.9.99"));
        assert!(newer("0.10.0", "0.9.15"));
        assert!(!newer("0.9.15", "0.9.15"));
        assert!(!newer("0.9.14", "0.9.15"));
        assert!(newer("0.9.15.1", "0.9.15"));
    }

    #[test]
    fn release_parsing_and_sums() {
        let v = serde_json::json!({
            "tag_name": "v0.9.16",
            "html_url": "https://github.com/x/y/releases/tag/v0.9.16",
            "assets": [
                {"name": "inxpire-xcp-control_0.9.16_amd64.deb", "browser_download_url": "https://h/deb"},
                {"name": "inXpire-Hypervisor-Control-0.9.16.dmg", "browser_download_url": "https://h/dmg"},
                {"name": "inxpire-xcp-control.exe", "browser_download_url": "https://h/exe"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://h/sums"}
            ]
        });
        let r = parse_release(&v).unwrap();
        assert_eq!(r.version, "0.9.16");
        assert_eq!(r.sums_url.as_deref(), Some("https://h/sums"));
        assert!(r.asset.is_some());
        let sums = "abc123  inxpire-xcp-control_0.9.16_amd64.deb\nDEF456  inxpire-xcp-control.exe\n";
        assert_eq!(expected_sum(sums, "inxpire-xcp-control.exe").as_deref(), Some("def456"));
        assert_eq!(expected_sum(sums, "missing"), None);
    }

    /// Live check against GitHub: `cargo test -- --ignored updater`
    #[test]
    #[ignore]
    fn live_latest_release() {
        let r = latest().expect("GitHub answered");
        println!("latest: {:?}", r);
        assert!(!r.version.is_empty());
        let (name, url) = r.asset.clone().expect("asset for this platform");
        let sums = String::from_utf8(http_get(r.sums_url.as_deref().unwrap(), 64 * 1024).unwrap()).unwrap();
        assert!(expected_sum(&sums, &name).is_some());
        let bytes = download_verified(&name, &url, &r).expect("download + signature + checksum");
        println!("{}: {} bytes, checksum ok", name, bytes.len());
    }

    #[test]
    fn asset_names_must_be_plain_file_names() {
        for bad in ["", "../x.deb", "a/b.deb", "a\\b.exe", "..", ".hidden.deb", "/etc/passwd", "x\n.deb", "C:evil.exe"] {
            assert!(!safe_file_name(bad), "{:?} accepted", bad);
        }
        assert!(safe_file_name("inxpire-xcp-control_0.9.37_amd64.deb") && safe_file_name("inXpire-Hypervisor-Control-0.9.37.dmg"));
        let v = serde_json::json!({"tag_name": "v1.0.0", "assets": [{"name": "../../inxpire-xcp-control_1.0.0_amd64.deb", "browser_download_url": "https://h/x"}]});
        assert!(parse_release(&v).unwrap().asset.is_none(), "unsafe names are dropped");
    }

    #[test]
    fn staged_files_are_private_and_new() {
        let dir = std::env::temp_dir().join(format!("ihc-stage-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = stage_file(&dir, "pkg.deb", b"data").unwrap();
        assert!(p.starts_with(&dir) && p.to_string_lossy().ends_with("pkg.deb"));
        assert_eq!(std::fs::read(&p).unwrap(), b"data");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(stage_file(&dir, "../evil.deb", b"x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_signature_from_openssl() {
        // Throwaway key (not the release key): `openssl pkeyutl -sign -rawin` output
        let pk = hex32("1a03e73a7771fa48bc5956e68a4ea2f756c7fa2e419d81fa8b1a1ca8d7be87c1");
        let sig_hex = "18d8891da3ca7fd3b379c23bca0c1a9dc4725d17ad2ef7f2b7bfd625a7222fdc46004eb6fc9da0eb73eacb4a866647e3f229de5a2df0dd6b3fdb6aacd1197a0d";
        let sig: Vec<u8> = (0..64).map(|i| u8::from_str_radix(&sig_hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        let sums = b"abc123  inxpire-xcp-control_0.9.40_amd64.deb\n";
        assert!(verify_manifest(sums, &sig, &pk).is_ok());
        assert!(verify_manifest(b"abc124  inxpire-xcp-control_0.9.40_amd64.deb\n", &sig, &pk).is_err(), "changed list");
        assert!(verify_manifest(sums, &sig, &UPDATE_PUBLIC_KEY).is_err(), "other key");
        assert!(verify_manifest(sums, &sig[..63], &pk).is_err());
    }

    #[test]
    fn chunked_bodies() {
        assert_eq!(dechunk(b"4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n").unwrap(), b"Wikipedia");
        assert!(dechunk(b"9\r\nshort\r\n").is_err());
    }
}
