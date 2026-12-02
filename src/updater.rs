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

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const REPO: &str = "cybercecco/hypervisor-control";
const USER_AGENT: &str = "inxpire-hypervisor-control-updater";
const MAX_DOWNLOAD: usize = 200 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Release page
    pub page: String,
    /// (file name, download URL) of the package for this platform
    pub asset: Option<(String, String)>,
    pub sums_url: Option<String>,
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
    let bytes = match download_verified(&name, &url, rel.sums_url.as_deref()) {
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
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        page: v.get("html_url").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
        asset: assets.iter().find(|(n, _)| platform_asset(n)).cloned(),
        sums_url: assets.iter().find(|(n, _)| n == "SHA256SUMS.txt").map(|(_, u)| u.clone()),
    })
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

fn download_verified(name: &str, url: &str, sums_url: Option<&str>) -> Result<Vec<u8>, String> {
    let sums_url = sums_url.ok_or("the release has no SHA256SUMS.txt")?;
    let sums = String::from_utf8_lossy(&http_get(sums_url, 64 * 1024)?).to_string();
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

fn install_package(name: &str, bytes: &[u8]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(target_os = "linux") {
        let deb = std::env::temp_dir().join(name);
        std::fs::write(&deb, bytes).map_err(|e| e.to_string())?;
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
    let tmp = std::env::temp_dir().join(format!("inxpire-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let dmg = tmp.join(name);
    std::fs::write(&dmg, bytes).map_err(|e| e.to_string())?;
    let mnt = tmp.join("mnt");
    let run = |cmd: &str, args: &[&std::ffi::OsStr]| -> Result<(), String> {
        let st = std::process::Command::new(cmd).args(args).status().map_err(|e| format!("{}: {}", cmd, e))?;
        if st.success() { Ok(()) } else { Err(format!("{} ended with {}", cmd, st)) }
    };
    // `diskutil image` (recent macOS); `hdiutil attach` (deprecated there) on older systems without it
    std::fs::create_dir_all(&mnt).map_err(|e| e.to_string())?;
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

/// GET over HTTPS (system certificate store), following redirects, up to `max` bytes.
fn http_get(url: &str, max: usize) -> Result<Vec<u8>, String> {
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

fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(b.len());
    loop {
        let eol = b.windows(2).position(|w| w == b"\r\n").ok_or("bad chunked body")?;
        let size_txt = String::from_utf8_lossy(&b[..eol]);
        let size = usize::from_str_radix(size_txt.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "bad chunk size")?;
        b = &b[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if b.len() < size + 2 {
            return Err("truncated chunked body".into());
        }
        out.extend_from_slice(&b[..size]);
        b = &b[size + 2..];
    }
}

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
        let bytes = download_verified(&name, &url, r.sums_url.as_deref()).expect("download + checksum");
        println!("{}: {} bytes, checksum ok", name, bytes.len());
    }

    #[test]
    fn chunked_bodies() {
        assert_eq!(dechunk(b"4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n").unwrap(), b"Wikipedia");
        assert!(dechunk(b"9\r\nshort\r\n").is_err());
    }
}
