//! Latest guest agent versions, read from their official repositories, and the comparison with
//! the ones installed in the VMs.
//!
//! - XCP-ng, Linux: releases of github.com/xenserver/xe-guest-utilities
//! - XCP-ng, Windows: releases of github.com/xcp-ng/win-pv-drivers
//! - Proxmox, Windows: virtio-win (fedorapeople.org)
//! - Proxmox, Linux: the repository of the VM's own distribution. QEMU publishes no packages, so
//!   an agent is outdated only when its distribution offers a newer one.
//!
//! Versions, names and checksums end up in scripts run as administrator: whatever does not look
//! exactly as expected is refused here.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::updater::{http_get, redirect_of};

const VIRTIO: &str = "https://fedorapeople.org/groups/virt/virtio-win/direct-downloads";

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub url: String,
    /// `None`: the publisher gives no checksum
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub files: Vec<File>,
}

impl Release {
    pub fn file(&self, start: &str, end: &str) -> Option<&File> {
        self.files.iter().find(|f| f.name.strip_prefix(start).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())) && f.name.ends_with(end))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Latest {
    pub xe_linux: Option<Release>,
    pub xcp_windows: Option<Release>,
    /// QEMU guest agent alone / with the VirtIO drivers
    pub qga_windows: Option<Release>,
    pub virtio_windows: Option<Release>,
    /// "debian:12" -> version of qemu-guest-agent in that distribution
    pub distro: BTreeMap<String, String>,
}

/// xe-guest-utilities known when this version of the app was built, for when GitHub does not answer.
pub fn known_xe_linux() -> Release {
    let base = "https://github.com/xenserver/xe-guest-utilities/releases/download/v10.0.0";
    let file = |name: &str, sha: &str| File { name: name.into(), url: format!("{}/{}", base, name), sha256: Some(sha.into()) };
    Release {
        version: "10.0.0".into(),
        files: vec![
            file("xe-guest-utilities_10.0.0-1_amd64.deb", "62fa81534a6a0e762ffe40e91fe1e2f3f4850a4270304928eb4aff647a914b13"),
            file("xe-guest-utilities_10.0.0-1_i386.deb", "4f97ef982b1e7edcb94d9dbeb353fef07bcd61b0d2afa339edf04486d47d7b98"),
            file("xe-guest-utilities-10.0.0-1.x86_64.rpm", "560199b70051925c221d96f8bf0562ff9ea26734551ffcb82360e601b7ff3b92"),
            file("xe-guest-utilities-xenstore-10.0.0-1.x86_64.rpm", "586c8969982ce9e03203faac8a8a143b4de1f19850c98d8efa74b1a35bbb0fb4"),
        ],
    }
}

// ---------------------------------------------------------------- comparison

/// Leading numbers of a version: "1:7.2+dfsg-7" -> [7, 2], "9.2.445-0" -> [9, 2, 445].
pub fn numbers(v: &str) -> Vec<u64> {
    let v = v.trim();
    let v = v.split_once(':').map(|(_, r)| r).unwrap_or(v);
    let v = v.split(|c: char| !(c.is_ascii_digit() || c == '.')).next().unwrap_or("");
    v.split('.').map_while(|p| p.parse().ok()).collect()
}

/// `installed` comes before `latest`, on the parts both have ("7.2.22" is not older than "7.2").
pub fn older(installed: &str, latest: &str) -> bool {
    let (a, b) = (numbers(installed), numbers(latest));
    let n = a.len().min(b.len());
    n > 0 && a[..n] < b[..n]
}

// ---------------------------------------------------------------- reading

fn safe_name(n: &str) -> bool {
    !n.is_empty() && n.len() < 120 && !n.starts_with(['.', '-']) && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn safe_version(v: &str) -> bool {
    v.len() < 24 && numbers(v).len() >= 2 && v.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn github(repo: &str) -> Result<Release, String> {
    let body = http_get(&format!("https://api.github.com/repos/{}/releases/latest", repo), 4 << 20)?;
    parse_github(repo, &serde_json::from_slice(&body).map_err(|e| e.to_string())?)
}

/// Only files with a checksum, from the release's own address.
fn parse_github(repo: &str, v: &serde_json::Value) -> Result<Release, String> {
    let tag = v["tag_name"].as_str().unwrap_or("");
    let version = tag.trim_start_matches('v').to_string();
    if !safe_version(&version) {
        return Err(format!("unexpected release name of {}", repo));
    }
    let base = format!("https://github.com/{}/releases/download/{}/", repo, tag);
    let files = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let name = a["name"].as_str().filter(|n| safe_name(n))?;
            let sha = a["digest"].as_str()?.strip_prefix("sha256:").filter(|h| is_sha256(h))?;
            Some(File { name: name.into(), url: format!("{}{}", base, name), sha256: Some(sha.to_ascii_lowercase()) })
        })
        .collect();
    Ok(Release { version, files })
}

pub fn is_sha256(h: &str) -> bool {
    h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// `latest-*` redirects to the folder of the release (over plain HTTP: only its name is used).
fn virtio(latest: &str, archive: &str, prefix: &str, file: &str) -> Result<Release, String> {
    let to = redirect_of(&format!("{}/{}/", VIRTIO, latest))?;
    let folder = to.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    let version = parse_virtio_folder(&folder, prefix).ok_or("unexpected virtio-win folder name")?;
    Ok(Release { version, files: vec![File { name: file.into(), url: format!("{}/{}/{}/{}", VIRTIO, archive, folder, file), sha256: None }] })
}

/// "qemu-ga-win-110.2.3-2.el10" -> "110.2.3"
fn parse_virtio_folder(folder: &str, prefix: &str) -> Option<String> {
    let v = folder.strip_prefix(prefix)?.split('-').next()?;
    (safe_name(folder) && safe_version(v)).then(|| v.to_string())
}

/// Rows of Debian's and Ubuntu's `madison` service, as distribution -> version.
fn parse_madison(text: &str, ubuntu: bool) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for row in text.lines() {
        let f: Vec<&str> = row.split('|').map(str::trim).collect();
        let [name, version, suite, ..] = f[..] else { continue };
        if name != "qemu-guest-agent" || ["backports", "proposed", "experimental", "bpo"].iter().any(|w| suite.contains(w) || version.contains(w)) {
            continue;
        }
        let key = if ubuntu {
            suite.split(['/', '-']).next().filter(|s| safe_name(s)).map(|s| format!("ubuntu:{}", s))
        } else {
            // "...+deb12u18+b3": the release the package was built for
            version.split("deb").nth(1).map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).filter(|n| !n.is_empty()).map(|n| format!("debian:{}", n))
        };
        if let Some(key) = key {
            let old = out.get(&key);
            if old.is_none_or(|o| older(o, version)) {
                out.insert(key, version.to_string());
            }
        }
    }
    out
}

/// Highest qemu-guest-agent version in the listing of a package folder.
fn parse_listing(html: &str) -> Option<String> {
    html.split("qemu-guest-agent-")
        .skip(1)
        .filter_map(|r| {
            let v: String = r.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            safe_version(&v).then_some(v)
        })
        .max_by_key(|v| numbers(v))
}

fn text(url: &str) -> Result<String, String> {
    http_get(url, 8 << 20).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn read_distros(wanted: &BTreeSet<String>, out: &mut BTreeMap<String, String>) -> bool {
    let mut ok = true;
    let mut add = |r: Result<BTreeMap<String, String>, String>| match r {
        Ok(m) => out.extend(m),
        Err(_) => ok = false,
    };
    if wanted.iter().any(|w| w.starts_with("debian:")) {
        add(text("https://api.ftp-master.debian.org/madison?package=qemu-guest-agent&text=on").map(|t| parse_madison(&t, false)));
    }
    if wanted.iter().any(|w| w.starts_with("ubuntu:")) {
        add(text("https://people.canonical.com/~ubuntu-archive/madison.cgi?package=qemu-guest-agent&a=amd64&text=on").map(|t| parse_madison(&t, true)));
    }
    for w in wanted {
        let Some((id, major)) = w.split_once(':') else { continue };
        if major.is_empty() || major.len() > 2 || !major.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let url = match id {
            "rocky" => format!("https://dl.rockylinux.org/pub/rocky/{}/AppStream/x86_64/os/Packages/q/", major),
            "almalinux" => format!("https://repo.almalinux.org/almalinux/{}/AppStream/x86_64/os/Packages/", major),
            _ => continue,
        };
        add(text(&url).map(|t| parse_listing(&t).map(|v| (w.clone(), v)).into_iter().collect()));
    }
    ok
}

/// Distribution key of an `agent/get-osinfo` answer ("debian:12", "ubuntu:noble", "rocky:9").
pub fn distro_key(info: &serde_json::Value) -> String {
    let s = |k: &str| info[k].as_str().unwrap_or("").to_ascii_lowercase();
    let id = s("id");
    let n = match id.as_str() {
        // "24.04.1 LTS (Noble Numbat)"
        "ubuntu" => s("version").split('(').nth(1).and_then(|r| r.split([' ', ')']).next()).unwrap_or("").to_string(),
        _ => s("version-id").split('.').next().unwrap_or("").to_string(),
    };
    if safe_name(&id) && safe_name(&n) { format!("{}:{}", id, n) } else { String::new() }
}

// ---------------------------------------------------------------- shared state

struct State {
    latest: Arc<Latest>,
    /// Distributions of the VMs, and those of the last reading
    wanted: BTreeSet<String>,
    read: BTreeSet<String>,
    next: Option<Instant>,
    busy: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| State { latest: Default::default(), wanted: Default::default(), read: Default::default(), next: None, busy: false }))
}

/// Versions read so far (empty until the first answer).
pub fn latest() -> Arc<Latest> {
    with(|s| s.latest.clone())
}

/// Fixed versions for debug screenshots.
#[cfg(debug_assertions)]
pub fn set_demo(l: Latest) {
    with(|s| s.latest = Arc::new(l));
}

/// Read the versions in the background: at the first call, every 6 hours, and when a VM with a
/// distribution not seen yet appears.
pub fn refresh_if_needed(distros: impl Iterator<Item = String>) {
    let start = with(|s| {
        s.wanted.extend(distros.filter(|d| !d.is_empty()));
        begin(s)
    });
    let Some((wanted, old)) = start else { return };
    let spawned = std::thread::Builder::new().name("agent-versions".into()).spawn(move || {
        let (new, complete) = read(&wanted, old);
        with(|s| finished(s, new, complete, &wanted));
    });
    if spawned.is_err() {
        with(|s| s.busy = false);
    }
}

/// What to read now, if it is time.
fn begin(s: &mut State) -> Option<(BTreeSet<String>, Latest)> {
    let due = s.wanted != s.read || s.next.is_none_or(|t| Instant::now() >= t);
    (due && !s.busy).then(|| {
        s.busy = true;
        (s.wanted.clone(), (*s.latest).clone())
    })
}

/// `read`: the distributions asked for; others may have been added in the meantime.
fn finished(s: &mut State, new: Latest, complete: bool, read: &BTreeSet<String>) {
    s.latest = Arc::new(new);
    s.busy = false;
    s.read = read.clone();
    s.next = Some(Instant::now() + Duration::from_secs(if complete { 6 * 3600 } else { 15 * 60 }));
}

/// What cannot be read keeps its previous value.
fn read(wanted: &BTreeSet<String>, mut l: Latest) -> (Latest, bool) {
    let mut complete = true;
    let mut set = |slot: &mut Option<Release>, r: Result<Release, String>| match r {
        Ok(r) => *slot = Some(r),
        Err(_) => complete = false,
    };
    set(&mut l.xe_linux, github("xenserver/xe-guest-utilities"));
    set(&mut l.xcp_windows, github("xcp-ng/win-pv-drivers"));
    set(&mut l.qga_windows, virtio("latest-qemu-ga", "archive-qemu-ga", "qemu-ga-win-", "qemu-ga-x86_64.msi"));
    set(&mut l.virtio_windows, virtio("latest-virtio", "archive-virtio", "virtio-win-", "virtio-win-guest-tools.exe"));
    let distros = read_distros(wanted, &mut l.distro);
    (l, complete && distros)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        assert!(older("7.4.50-1", "10.0.0"));
        assert!(older("9.2.385-0", "9.2.445"));
        assert!(!older("9.2.445-0", "9.2.445"));
        assert!(!older("10.0.1", "10.0.0"));
        assert!(!older("7.2.22", "1:7.2+dfsg-7+deb12u18"), "same package, more digits");
        assert!(older("109.1.0", "110.2.3"));
        assert!(!older("", "10.0.0") && !older("abc", "1.0"));
    }

    #[test]
    fn github_releases_are_checked() {
        let sha = "a".repeat(64);
        let v = serde_json::json!({"tag_name": "v10.0.0", "assets": [
            {"name": "xe-guest-utilities_10.0.0-1_amd64.deb", "digest": format!("sha256:{}", sha), "browser_download_url": "https://evil.example/x"},
            {"name": "xe-guest-utilities-xenstore-10.0.0-1.x86_64.rpm", "digest": format!("sha256:{}", sha)},
            {"name": "xe-guest-utilities-10.0.0-1.x86_64.rpm", "digest": format!("sha256:{}", sha)},
            {"name": "no-checksum.deb", "digest": null},
            {"name": "a';reboot;'.deb", "digest": format!("sha256:{}", sha)},
            {"name": "bad.deb", "digest": "sha256:$(reboot)"}]});
        let r = parse_github("o/r", &v).unwrap();
        assert_eq!(r.files.len(), 3);
        assert_eq!(r.files[0].url, "https://github.com/o/r/releases/download/v10.0.0/xe-guest-utilities_10.0.0-1_amd64.deb");
        assert_eq!(r.file("xe-guest-utilities-", ".x86_64.rpm").unwrap().name, "xe-guest-utilities-10.0.0-1.x86_64.rpm");
        assert!(parse_github("o/r", &serde_json::json!({"tag_name": "v1.0;x"})).is_err());
    }

    #[test]
    fn distribution_versions() {
        let d = parse_madison("qemu-guest-agent | 1:7.2+dfsg-7+deb12u18+b3 | oldstable | amd64\nqemu-guest-agent | 1:10.0.2+ds-2+deb13u1~bpo12+1 | oldstable-backports | amd64\nqemu-guest-agent | 1:10.0.13+ds-0+deb13u1 | stable | amd64\nqemu-guest-agent | 1:11.1.4+ds-1 | testing | amd64\n", false);
        assert_eq!(d.into_iter().collect::<Vec<_>>(), vec![("debian:12".into(), "1:7.2+dfsg-7+deb12u18+b3".into()), ("debian:13".into(), "1:10.0.13+ds-0+deb13u1".to_string())]);
        let u = parse_madison(" qemu-guest-agent | 1:8.2.2+ds-0ubuntu1 | noble/universe | amd64\n qemu-guest-agent | 1:8.2.2+ds-0ubuntu1.20 | noble-updates/universe | amd64\n", true);
        assert!(!older("8.2.2", &u["ubuntu:noble"]));
        assert_eq!(parse_listing("<a href=\"qemu-guest-agent-9.1.0-5.el9.x86_64.rpm\">x</a> qemu-guest-agent-10.1.0-24.el9_9.1.x86_64.rpm").unwrap(), "10.1.0");
        assert_eq!(parse_virtio_folder("qemu-ga-win-110.2.3-2.el10", "qemu-ga-win-").unwrap(), "110.2.3");
        assert_eq!(parse_virtio_folder("qemu-ga-win-1';x", "qemu-ga-win-"), None);
        assert_eq!(distro_key(&serde_json::json!({"id": "ubuntu", "version": "24.04.1 LTS (Noble Numbat)", "version-id": "24.04"})), "ubuntu:noble");
        assert_eq!(distro_key(&serde_json::json!({"id": "rocky", "version-id": "9.5"})), "rocky:9");
        assert_eq!(distro_key(&serde_json::json!({})), "");
    }

    #[test]
    fn distributions_seen_while_reading_are_not_lost() {
        let mut s = State { latest: Default::default(), wanted: Default::default(), read: Default::default(), next: None, busy: false };
        let (first, l) = begin(&mut s).unwrap();
        s.wanted.insert("debian:12".into());
        assert!(begin(&mut s).is_none(), "one reading at a time");
        finished(&mut s, l, true, &first);
        let (second, l) = begin(&mut s).expect("again at once");
        assert!(second.contains("debian:12"));
        finished(&mut s, l, true, &second);
        assert!(begin(&mut s).is_none());
    }

    /// Reads the real repositories.
    #[test]
    #[ignore]
    fn live_latest_agents() {
        let wanted = ["debian:12", "ubuntu:noble", "rocky:9", "almalinux:9"].iter().map(|s| s.to_string()).collect();
        let (l, complete) = read(&wanted, Latest::default());
        for r in [&l.xe_linux, &l.xcp_windows, &l.qga_windows, &l.virtio_windows] {
            let r = r.as_ref().expect("read");
            println!("{} {:?}", r.version, r.files.iter().map(|f| (&f.url, f.sha256.is_some())).collect::<Vec<_>>());
        }
        println!("{:?}", l.distro.iter().filter(|(k, _)| wanted.contains(*k)).collect::<Vec<_>>());
        assert!(complete && wanted.iter().all(|w| l.distro.contains_key(w)));
    }
}
