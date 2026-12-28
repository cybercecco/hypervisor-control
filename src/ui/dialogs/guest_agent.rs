//! "Install the guest agent" window: XCP-ng guest tools or QEMU guest agent, installed or updated
//! with the login the VM has in the Remote tab: over SSH on Linux, over WinRM on Windows
//! (see `win_agent`), after a snapshot. Windows VMs are never restarted from here.

use crate::ui::theme::Bold as _;
use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};

use crate::agents::Latest;
use crate::config::{RemoteConnection, RemoteProtocol};
use crate::model::{ClusterState, VmRecord};
use crate::ssh::SshTarget;

/// Exit codes of the script.
const EXIT_NO_PACKAGE: u32 = 42;
const EXIT_NEEDS_POWER_CYCLE: u32 = 43;
const EXIT_NOT_ROOT: u32 = 44;
const EXIT_OTHER_MACHINE: u32 = 45;
const EXIT_NOT_RUNNING: u32 = 46;

/// xe-guest-utilities reports the addresses of cards named enX0 from 7.31; some distributions
/// added it to their 7.30, which is then too old only when no address arrives.
const NAMES_ENX: (u32, u32) = (7, 31);
const MAYBE_ENX: (u32, u32) = (7, 30);

/// Agents of XCP-ng Linux guests with their own numbering: the Rust xen-guest-agent.
fn other_numbering(version: &str) -> bool {
    version.contains("proto")
}

/// XCP-ng guest tools of a Linux VM too old for cards named enX0.
pub fn misses_enx(vm: &VmRecord, proxmox: bool) -> bool {
    let crate::model::GuestAgent::Running(version) = &vm.agent else { return false };
    let mut n = version.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0));
    let n = (n.next().unwrap_or(0), n.next().unwrap_or(0));
    let no_address = matches!(vm.ip_address.as_str(), "" | "---");
    !proxmox && !version.is_empty() && !other_numbering(version) && !is_windows(vm) && n < NAMES_ENX && (n != MAYBE_ENX || no_address)
}

/// Latest official version for this VM, when there is one its agent can be compared with.
pub fn latest_for(vm: &VmRecord, proxmox: bool, latest: &Latest) -> Option<String> {
    let crate::model::GuestAgent::Running(version) = &vm.agent else { return None };
    let release = |r: &Option<crate::agents::Release>| r.as_ref().map(|r| r.version.clone());
    match (proxmox, is_windows(vm)) {
        (true, true) => release(&latest.qga_windows),
        (true, false) => latest.distro.get(&vm.agent_distro).cloned(),
        (false, true) => {
            // XenServer's own tools are another product, with close numbers (9.3.x, 9.4.x)
            let n = crate::agents::numbers(version);
            let xcp = n.starts_with(&[8, 2]) || (n.first() == Some(&9) && n.get(2).is_some_and(|m| *m >= 100));
            if xcp && !vm.vendor_device { release(&latest.xcp_windows) } else { None }
        }
        (false, false) => {
            // Systems the official packages do not cover
            let os = vm.os_name.to_lowercase();
            let other = ["alpine", "arch", "gentoo", "nixos", "void", "bsd", "sense"].iter().any(|n| os.contains(n));
            if other || other_numbering(version) { None } else { release(&latest.xe_linux) }
        }
    }
}

/// "1:7.2+dfsg-7+deb12u18" -> "7.2"
fn short(version: &str) -> String {
    let n = crate::agents::numbers(version);
    if n.is_empty() { version.to_string() } else { n.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(".") }
}

/// What is wrong with the agent of a running VM.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// Not installed, not answering or turned off
    Absent(String),
    Outdated(String),
}

/// `None`: the agent is fine, or nothing is known (VM not running, container, just started).
pub fn problem(vm: &VmRecord, proxmox: bool) -> Option<Problem> {
    problem_with(vm, proxmox, &crate::agents::latest())
}

fn problem_with(vm: &VmRecord, proxmox: bool, latest: &Latest) -> Option<Problem> {
    use crate::model::GuestAgent as A;
    if vm.is_container() || vm.is_template || vm.power_state != crate::model::VmPowerState::Running {
        return None;
    }
    let name = if proxmox { "QEMU guest agent" } else { "Guest tools" };
    match &vm.agent {
        // The agent reports a little after the guest has started
        A::Missing if just_started(vm) => None,
        A::Missing => Some(Problem::Absent(format!("{} not installed", name))),
        A::NoAnswer => Some(Problem::Absent(format!("{} not answering: not installed or stopped", name))),
        A::Disabled => Some(Problem::Absent(format!("{} turned off in the VM options", name))),
        A::Running(v) => match latest_for(vm, proxmox, latest) {
            Some(l) if crate::agents::older(v, &l) => {
                let whose = if proxmox && !is_windows(vm) { "its distribution has" } else { "latest" };
                Some(Problem::Outdated(format!("{} outdated (version {}, {} {})", name, v, whose, short(&l))))
            }
            _ if misses_enx(vm, proxmox) => Some(Problem::Outdated(format!("{} outdated (version {})", name, v))),
            _ => None,
        },
        _ => None,
    }
}

pub fn just_started(vm: &VmRecord) -> bool {
    (1..120).contains(&vm.uptime_seconds)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Install,
    Iso,
    /// Agent there but too old
    Update,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    Running(String),
    /// XCP-ng: the distribution has no package, the tools ISO is needed
    NeedIso,
    /// Windows: checks passed, the installation waits for `Open::go`
    Checked,
    Done(Result<String, String>),
}

#[derive(Clone)]
struct Job {
    log: Arc<Mutex<String>>,
    state: Arc<Mutex<JobState>>,
}

impl Job {
    fn state(&self) -> JobState {
        self.state.lock().map(|s| s.clone()).unwrap_or(JobState::Done(Err("internal error".into())))
    }
}

struct Open {
    /// Pool the VM belongs to
    slot: u64,
    vm: VmRecord,
    vm_key: String,
    proxmox: bool,
    update: bool,
    /// MAC addresses of the VM: the machine that answers must have one of them
    macs: Vec<String>,
    job: Option<Job>,
    /// CD drive the tools ISO was put in, to empty it at the end
    iso_drive: Option<String>,
    iso_tried: bool,
    reported: bool,
    /// Windows: snapshot before the installation
    take_snapshot: bool,
    /// Snapshot under way: name, start, snapshot errors in the log before it
    snapshot: Option<(String, std::time::Instant, usize)>,
    snapshot_done: bool,
    /// Lets a checked Windows installation go on, or stops it
    go: Option<std::sync::mpsc::Sender<Result<(), String>>>,
    option_enabled: bool,
}

#[derive(Default)]
pub struct GuestAgentDialog(Option<Open>);

pub enum AgentAction {
    None,
    /// No login for this VM yet: ask for it
    AddLogin(Box<VmRecord>, RemoteProtocol),
    /// Disks only
    Snapshot { slot: u64, vm_ref: String, name: String },
    TrustHost { key: String, fingerprint: String },
    /// Proxmox: turn on the guest agent option of the VM
    EnableOption { slot: u64, vm_ref: String },
    InsertIso { slot: u64, vbd_ref: String, vdi_ref: String },
    EjectIso { slot: u64, vbd_ref: String },
    OpenUrl(&'static str),
    OpenConsole { slot: u64, vm_ref: String },
    Finished { vm: String, result: Result<String, String> },
}

pub fn is_windows(vm: &VmRecord) -> bool {
    vm.os_name.to_lowercase().contains("windows")
}

impl GuestAgentDialog {
    pub fn open(&mut self, slot: u64, state: &ClusterState, vm: &VmRecord) {
        if self.0.as_ref().is_some_and(|o| o.job.as_ref().is_some_and(|j| !matches!(j.state(), JobState::Done(_)))) {
            return; // one installation at a time: its window is open
        }
        self.0 = Some(Open {
            slot,
            vm: vm.clone(),
            vm_key: state.vm_key(vm),
            proxmox: state.is_proxmox(),
            update: matches!(problem(vm, state.is_proxmox()), Some(Problem::Outdated(_))),
            take_snapshot: is_windows(vm),
            snapshot: None,
            snapshot_done: false,
            go: None,
            option_enabled: false,
            macs: state.vifs.iter().filter(|v| v.vm_ref == vm.opaque_ref).map(|v| v.mac.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect(),
            job: None,
            iso_drive: None,
            iso_tried: false,
            reported: false,
        });
    }

    pub fn slot(&self) -> Option<u64> {
        self.0.as_ref().map(|o| o.slot)
    }
}

/// Official packages for the script: (version, deb amd64, deb i386, rpm, rpm of the xenstore tools).
/// The release known to the app stands in when the latest one lacks a file.
type Packages = (String, [crate::agents::File; 4]);

fn packages(latest: &Latest) -> Packages {
    let pick = |r: &crate::agents::Release| {
        let f = |start: &str, end: &str| r.file(start, end).filter(|f| f.sha256.is_some()).cloned();
        Some((r.version.clone(), [f("xe-guest-utilities_", "_amd64.deb")?, f("xe-guest-utilities_", "_i386.deb")?, f("xe-guest-utilities-", ".x86_64.rpm")?, f("xe-guest-utilities-xenstore-", ".x86_64.rpm")?]))
    };
    latest.xe_linux.as_ref().and_then(pick).or_else(|| pick(&crate::agents::known_xe_linux())).expect("known release is complete")
}

/// The shell script run in the guest, as root.
fn script(proxmox: bool, macs: &[String], mode: Mode, (release, files): &Packages) -> String {
    let [deb64, deb32, rpm64, rpm_xs] = files;
    let sum = |f: &crate::agents::File| f.sha256.clone().unwrap_or_default();
    let macs = macs.iter().filter(|m| m.chars().all(|c| c.is_ascii_hexdigit() || c == ':')).cloned().collect::<Vec<_>>().join(" ");
    let (apt, rpm, apk, zypp, pac, units, daemons) = if proxmox {
        ("qemu-guest-agent", "qemu-guest-agent", "qemu-guest-agent", "qemu-guest-agent", "qemu-guest-agent", "qemu-guest-agent", "qemu-ga")
    } else {
        ("xe-guest-utilities", "xe-guest-utilities-latest", "xe-guest-utilities", "", "", "xe-linux-distribution xe-guest-utilities xe-daemon xen-guest-agent", "xe-daemon xen-guest-agent")
    };
    format!(
        r#"exec </dev/null 2>&1
PATH=$PATH:/usr/local/sbin:/usr/sbin:/sbin
export PATH DEBIAN_FRONTEND=noninteractive
[ "$(id -u)" = 0 ] || {{ echo "Administrator rights (root or sudo) are needed."; exit {not_root}; }}
found=
for m in {macs}; do
  for f in /sys/class/net/*/address; do
    [ -r "$f" ] && [ "$(tr A-Z a-z < "$f")" = "$m" ] && found=1
  done
done
[ -n "$found" ] || {{ echo "No network card of this machine belongs to the VM."; exit {other}; }}
running() {{ for d in {daemons}; do cat /proc/[0-9]*/comm 2>/dev/null | grep -qx "$d" && return 0; done; return 1; }}
enable_agent() {{
  # a daemon whose file was replaced by an update
  for p in /proc/[0-9]*; do
    case "$(readlink "$p/exe" 2>/dev/null)" in */xe-daemon*deleted*) kill "${{p#/proc/}}"; sleep 1;; esac
  done
  command -v systemctl >/dev/null 2>&1 && systemctl daemon-reload >/dev/null 2>&1
  for u in {units}; do
    if command -v systemctl >/dev/null 2>&1 && systemctl cat "$u" >/dev/null 2>&1; then
      systemctl enable "$u" >/dev/null 2>&1
      systemctl restart "$u"
    elif command -v rc-update >/dev/null 2>&1 && [ -e "/etc/init.d/$u" ]; then
      rc-update add "$u" default
      rc-service "$u" restart
    elif [ -x "/etc/init.d/$u" ]; then
      command -v chkconfig >/dev/null 2>&1 && chkconfig "$u" on
      "/etc/init.d/$u" restart
    fi
  done
  sleep 2
}}
finish() {{
  enable_agent
  running && {{ echo "The agent is running."; exit 0; }}
  {device_check}
  echo "Installed, but the agent did not start."
  exit {not_running}
}}
fetch() {{
  echo "Downloading $1"
  if command -v curl >/dev/null 2>&1; then curl -fsSL --connect-timeout 20 --max-time 180 -o "$tmp/$1" "{url}/$1"
  else wget -q -T 60 -O "$tmp/$1" "{url}/$1"
  fi || {{ echo "Download failed: the VM must reach github.com."; return 1; }}
  echo "$2  $tmp/$1" | sha256sum -c - >/dev/null 2>&1 || {{ echo "Wrong checksum: file discarded."; return 1; }}
}}
official() {{
  echo "Official xe-guest-utilities {release}:"
  if command -v apt-get >/dev/null 2>&1; then
    command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1 || apt-get -o DPkg::Lock::Timeout=60 install -y -q curl ca-certificates
    case "$(dpkg --print-architecture)" in
      amd64) f={deb64}; h={deb64_hash};;
      i386) f={deb32}; h={deb32_hash};;
      *) echo "No official package for this processor."; return 1;;
    esac
    fetch "$f" "$h" && chmod 755 "$tmp" && apt-get -o DPkg::Lock::Timeout=60 -o Dpkg::Options::=--force-confnew install -y -q "$tmp/$f"
  elif command -v rpm >/dev/null 2>&1; then
    [ "$(uname -m)" = x86_64 ] || {{ echo "No official package for this processor."; return 1; }}
    f={rpm64}; g={rpm_xs}
    fetch "$f" {rpm_hash} && fetch "$g" {rpm_xs_hash} || return 1
    # the EPEL package has the same files under another name
    rpm -q xe-guest-utilities-latest >/dev/null 2>&1 && {{ rpm -e xe-guest-utilities-latest || return 1; }}
    if command -v dnf >/dev/null 2>&1; then dnf install -y "$tmp/$f" "$tmp/$g"
    elif command -v yum >/dev/null 2>&1; then yum install -y "$tmp/$f" "$tmp/$g"
    elif command -v zypper >/dev/null 2>&1; then zypper --non-interactive install --allow-unsigned-rpm "$tmp/$f" "$tmp/$g"
    else return 1
    fi
  else
    echo "No official package for this system."; return 1
  fi
}}
get_official() {{
  tmp=$(mktemp -d) || return 1
  official; r=$?
  rm -rf "$tmp"
  return $r
}}
if [ {update} = 1 ]; then
  if command -v apk >/dev/null 2>&1; then
    apk add -U -u {apk} || exit 1
  elif [ {proxmox} = 0 ]; then
    get_official || {{ echo "The agent was not updated."; exit 1; }}
  elif command -v apt-get >/dev/null 2>&1; then
    apt-get -o DPkg::Lock::Timeout=60 update -q
    apt-get -o DPkg::Lock::Timeout=60 -o Dpkg::Options::=--force-confold install -y -q {apt} || exit 1
  elif command -v dnf >/dev/null 2>&1; then
    dnf upgrade -y --refresh {rpm} || exit 1
  elif command -v yum >/dev/null 2>&1; then
    yum update -y {rpm} || exit 1
  elif [ -n "{zypp}" ] && command -v zypper >/dev/null 2>&1; then
    zypper --non-interactive update {zypp} || exit 1
  elif [ -n "{pac}" ] && command -v pacman >/dev/null 2>&1; then
    pacman -S --noconfirm --needed {pac} || exit 1
  else
    echo "Unknown package manager: the agent was not updated."; exit 1
  fi
  finish
fi
if [ {iso} = 1 ]; then
  dir=$(mktemp -d)
  n=0
  while [ $n -lt 20 ]; do
    for d in /dev/sr0 /dev/sr1 /dev/cdrom /dev/xvdd; do
      [ -b "$d" ] || continue
      mount -o ro "$d" "$dir" 2>/dev/null || continue
      if [ -f "$dir/Linux/install.sh" ]; then
        echo "Installing from the guest tools ISO..."
        bash "$dir/Linux/install.sh" -n
        rc=$?
        umount "$dir"; rmdir "$dir"
        [ $rc = 0 ] || {{ echo "The installer of the ISO failed ($rc)."; exit 1; }}
        finish
      fi
      umount "$dir"
    done
    n=$((n+1)); sleep 3
  done
  rmdir "$dir"
  echo "The guest tools ISO did not appear in the VM."
  exit 1
fi
running && {{ echo "The agent is already installed and running."; enable_agent; exit 0; }}
ok=1
if [ {proxmox} = 0 ] && ! command -v apk >/dev/null 2>&1; then
  get_official; ok=$?
  [ $ok = 0 ] || echo "Trying the repositories of this system."
fi
if [ $ok = 0 ]; then :
elif command -v apt-get >/dev/null 2>&1; then
  apt-get -o DPkg::Lock::Timeout=60 update -q
  apt-get -o DPkg::Lock::Timeout=60 install -y -q {apt}; ok=$?
elif command -v dnf >/dev/null 2>&1; then
  dnf install -y {rpm}; ok=$?
elif command -v yum >/dev/null 2>&1; then
  yum install -y {rpm}; ok=$?
elif command -v apk >/dev/null 2>&1; then
  apk add {apk}; ok=$?
elif [ -n "{zypp}" ] && command -v zypper >/dev/null 2>&1; then
  zypper --non-interactive install {zypp}; ok=$?
elif [ -n "{pac}" ] && command -v pacman >/dev/null 2>&1; then
  pacman -S --noconfirm --needed {pac}; ok=$?
fi
[ $ok = 0 ] || {{ echo "No package from the repositories of this system."; exit {no_package}; }}
finish
"#,
        not_root = EXIT_NOT_ROOT,
        other = EXIT_OTHER_MACHINE,
        not_running = EXIT_NOT_RUNNING,
        no_package = EXIT_NO_PACKAGE,
        iso = (mode == Mode::Iso) as u8,
        update = (mode == Mode::Update) as u8,
        proxmox = proxmox as u8,
        url = deb64.url.rsplit_once('/').map(|u| u.0).unwrap_or(""),
        deb64 = deb64.name,
        deb64_hash = sum(deb64),
        deb32 = deb32.name,
        deb32_hash = sum(deb32),
        rpm64 = rpm64.name,
        rpm_hash = sum(rpm64),
        rpm_xs = rpm_xs.name,
        rpm_xs_hash = sum(rpm_xs),
        device_check = if proxmox {
            format!("[ -e /dev/virtio-ports/org.qemu.guest_agent.0 ] || {{ echo \"The VM has no guest agent device yet.\"; exit {}; }}", EXIT_NEEDS_POWER_CYCLE)
        } else {
            ":".into()
        },
    )
}

/// The script as one remote command: directly for root, else through sudo (password on stdin,
/// never on the command line).
fn remote_command(script: &str) -> String {
    let q = format!("'{}'", script.replace('\'', "'\\''"));
    format!("if [ \"$(id -u)\" = 0 ]; then exec sh -c {q}; else exec sudo -S -p '' sh -c {q}; fi")
}

fn target(c: &RemoteConnection) -> SshTarget {
    SshTarget {
        host: c.host.trim().to_string(),
        port: c.port(),
        username: c.username.clone(),
        password: c.password.clone(),
        private_key: c.private_key.clone(),
        key_passphrase: c.key_passphrase.clone(),
        cols: 80,
        rows: 24,
    }
}

fn outcome(exit: u32, proxmox: bool, mode: Mode) -> JobState {
    JobState::Done(match exit {
        0 if mode == Mode::Update => Ok("Guest agent updated and running. The new version shows here within a few minutes.".into()),
        0 => Ok("Guest agent installed and running.".into()),
        EXIT_NO_PACKAGE if !proxmox && mode == Mode::Install => return JobState::NeedIso,
        EXIT_NO_PACKAGE => Err("The package could not be installed: see the output above.".into()),
        EXIT_NEEDS_POWER_CYCLE => Ok("Installed. It will answer after the VM is shut down and started again (a restart from inside the VM is not enough).".into()),
        EXIT_NOT_ROOT => Err("This account has no administrator rights (root or sudo).".into()),
        EXIT_OTHER_MACHINE => Err("Stopped, nothing was changed: the machine that answers at this address is not this VM (no network card in common). Check the address in Remote.".into()),
        EXIT_NOT_RUNNING => Err("Installed, but the agent did not start: see the output above.".into()),
        1 if mode != Mode::Iso => Err("Refused: the account cannot use sudo, or the command failed. See the output above.".into()),
        n => Err(format!("The installation failed (exit code {}): see the output above.", n)),
    })
}

/// Text for the output area: no terminal control sequences.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' if it.peek() == Some(&'[') => {
                it.next();
                for k in it.by_ref() {
                    if ('@'..='~').contains(&k) {
                        break;
                    }
                }
            }
            '\r' if it.peek() == Some(&'\n') => {}
            '\r' => out.push('\n'),
            '\n' | '\t' => out.push(c),
            c if !c.is_control() => out.push(c),
            _ => {}
        }
    }
    out
}

fn run(open: &mut Open, c: &RemoteConnection, mode: Mode) {
    let job = open.job.get_or_insert_with(|| Job { log: Default::default(), state: Arc::new(Mutex::new(JobState::Running(String::new()))) }).clone();
    let set = |s: JobState| {
        if let Ok(mut g) = job.state.lock() {
            *g = s;
        }
    };
    set(JobState::Running(if mode == Mode::Iso { "Installing from the guest tools ISO...".into() } else { format!("Connecting to {} as {}...", c.host, c.username) }));
    let (proxmox, t) = (open.proxmox, target(c));
    let command = remote_command(&script(proxmox, &open.macs, mode, &packages(&crate::agents::latest())));
    let stdin = if t.username == "root" { Vec::new() } else { format!("{}\n", t.password).into_bytes() };
    let j = job.clone();
    let spawned = std::thread::Builder::new().name("guest-agent".into()).spawn(move || {
        let log = j.log.clone();
        let st = j.state.clone();
        let result = crate::ssh::exec(t, command, stdin, std::time::Duration::from_secs(900), move |bytes| {
            if let Ok(mut l) = log.lock() {
                l.push_str(&clean(&String::from_utf8_lossy(bytes)));
            }
            if let Ok(mut s) = st.lock() {
                *s = JobState::Running("Installing...".into());
            }
        });
        if let Ok(mut s) = j.state.lock() {
            *s = match result {
                Ok(exit) => outcome(exit, proxmox, mode),
                Err(e) => JobState::Done(Err(e)),
            };
        }
    });
    if let Err(e) = spawned {
        set(JobState::Done(Err(format!("Cannot start the installation: {}", e))));
    }
}

/// Job in the window, on the given state.
fn job(open: &mut Open, state: JobState) -> Job {
    let j = open.job.get_or_insert_with(|| Job { log: Default::default(), state: Arc::new(Mutex::new(JobState::Running(String::new()))) }).clone();
    if let Ok(mut g) = j.state.lock() {
        *g = state;
    }
    j
}

fn run_windows(open: &mut Open, c: &RemoteConnection) {
    let j = job(open, JobState::Running(format!("Connecting to {} as {}...", c.host, c.username)));
    let t = crate::win_agent::Target { host: c.host.trim().to_string(), username: c.username.clone(), password: c.password.clone(), domain: c.domain.clone() };
    let (proxmox, update, macs) = (open.proxmox, open.update, open.macs.clone());
    let power_cycle = proxmox && open.vm.agent == crate::model::GuestAgent::Disabled;
    let failed = j.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    open.go = Some(tx);
    let spawned = std::thread::Builder::new().name("guest-agent".into()).spawn(move || {
        let say = |text: &str| {
            if text.is_empty() {
                return;
            }
            if let Ok(mut l) = j.log.lock() {
                *l = clean(text);
            }
            if let Ok(mut s) = j.state.lock() {
                *s = JobState::Running("Installing...".into());
            }
        };
        let mut r = crate::win_agent::install(&t, proxmox, update, &macs, &crate::agents::latest(), &say, &|| {
            if let Ok(mut s) = j.state.lock() {
                *s = JobState::Checked;
            }
            let answer = rx.recv().unwrap_or_else(|_| Err("Cancelled: nothing was installed.".into()))?;
            if let Ok(mut s) = j.state.lock() {
                *s = JobState::Running("Starting the installation...".into());
            }
            Ok(answer)
        });
        if let (Ok(m), true) = (&mut r, power_cycle) {
            m.push_str(" It will answer after the VM is shut down and started again.");
        }
        if let Ok(mut s) = j.state.lock() {
            *s = JobState::Done(r);
        }
    });
    if let Err(e) = spawned {
        if let Ok(mut s) = failed.state.lock() {
            *s = JobState::Done(Err(format!("Cannot start the installation: {}", e)));
        }
    }
}

/// What is still to be done before a checked installation goes on; `None`: nothing now.
fn before_windows_install(o: &mut Open, state: &ClusterState) -> Option<AgentAction> {
    if o.proxmox && o.vm.agent == crate::model::GuestAgent::Disabled && !o.option_enabled {
        o.option_enabled = true;
        return Some(AgentAction::EnableOption { slot: o.slot, vm_ref: o.vm.opaque_ref.clone() });
    }
    let answer = match &o.snapshot {
        _ if !o.take_snapshot || o.snapshot_done => Some(Ok(())),
        None => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let digits: String = crate::pve::map::fmt_unix(now).chars().filter(|c| c.is_ascii_digit()).collect();
            let name = format!("before-guest-agent-{}", digits);
            o.snapshot = Some((name.clone(), std::time::Instant::now(), snapshot_errors(state)));
            return Some(AgentAction::Snapshot { slot: o.slot, vm_ref: o.vm.opaque_ref.clone(), name });
        }
        Some((name, since, errors)) => snapshot_state(state, name, *since, *errors),
    };
    if let Some(answer) = answer {
        o.snapshot_done |= o.snapshot.take().is_some() && answer.is_ok();
        if let Some(go) = o.go.take() {
            let _ = go.send(answer);
        }
    }
    None
}

/// Failed snapshots in the log of the pool.
fn snapshot_errors(state: &ClusterState) -> usize {
    state.events.iter().filter(|e| e.level == "ERROR" && e.description.to_lowercase().contains("snapshot")).count()
}

/// Outcome of the snapshot `name` asked for at `since`; `None`: still under way.
fn snapshot_state(state: &ClusterState, name: &str, since: std::time::Instant, errors_before: usize) -> Option<Result<(), String>> {
    // The message of the finished task, not the list: Proxmox lists snapshots still being taken
    if state.events.iter().any(|e| e.level == "INFO" && e.description.contains(name)) {
        Some(Ok(()))
    } else if snapshot_errors(state) > errors_before {
        Some(Err("The snapshot failed: nothing was installed. See the log, or go on without a snapshot.".into()))
    } else if since.elapsed().as_secs() > 600 {
        Some(Err("The snapshot did not appear in 10 minutes: nothing was installed.".into()))
    } else {
        None
    }
}

/// Empty CD drive of the VM and the guest tools ISO of the pool.
fn tools_iso(state: &ClusterState, vm_ref: &str) -> Result<(String, String), String> {
    let iso = state
        .vdis
        .iter()
        .find(|v| [&v.location, &v.name_label].iter().any(|n| matches!(n.to_lowercase().as_str(), "guest-tools.iso" | "xs-tools.iso")))
        .ok_or("This system has no package for the guest tools, and the pool has no guest-tools.iso.")?;
    let drive = state
        .vbds
        .iter()
        .find(|b| b.vm_ref == vm_ref && b.vbd_type.eq_ignore_ascii_case("cd") && b.empty)
        .ok_or("This system has no package for the guest tools, and the VM has no empty CD drive for the guest tools ISO: eject the disc, or add a drive, and try again.")?;
    Ok((drive.opaque_ref.clone(), iso.opaque_ref.clone()))
}

const WINDOWS_XCP: &str = "https://docs.xcp-ng.org/vms/";
const WINDOWS_PVE: &str = "https://pve.proxmox.com/wiki/Windows_VirtIO_Drivers";

fn linux_notes(ui: &mut egui::Ui, o: &Open, agent: &str, release: &str) {
    match (o.proxmox, o.update) {
        (false, true) => {
            ui.label(format!("The VM downloads the official package {} from github.com/xenserver, checks its checksum, installs it and restarts the agent. The VM is not restarted.", release));
        }
        (true, true) => {
            ui.label("The package is updated from the repositories of the system, and the agent restarted. The VM is not restarted.");
        }
        (false, false) => {
            ui.label(format!("The VM downloads the official package {} from github.com/xenserver, checks its checksum, installs it and starts the agent. The VM is not restarted.", release));
            ui.label("If that is not possible: the package of the system, then the guest tools ISO of the pool, ejected at the end.");
        }
        (true, false) => {
            ui.label(format!("The {} will be installed from the repositories of the system, enabled at boot and started. The VM is not restarted.", agent));
            ui.label("The guest agent option of the VM is turned on too.");
        }
    }
}

fn windows_notes(ui: &mut egui::Ui, o: &mut Open, latest: &Latest) {
    let version = |r: &Option<crate::agents::Release>| r.as_ref().map(|r| r.version.clone()).unwrap_or_else(|| "(version not read yet)".into());
    let amber = crate::ui::theme::rgb(190, 110, 0);
    if !o.proxmox {
        ui.label(format!("The VM downloads the official XCP-ng Windows Guest Tools {} from github.com/xcp-ng, checks checksum and signature, and installs them.", version(&latest.xcp_windows)));
        ui.colored_label(amber, "They replace the disk and network drivers: the network of the VM drops for a while, and the VM must be restarted afterwards. It is not restarted from here.");
    } else {
        ui.label(format!("The VM downloads the QEMU guest agent {} from the virtio-win site (fedorapeople.org) and installs it.", version(&latest.qga_windows)));
        if !o.update {
            ui.colored_label(amber, "If the VirtIO serial driver is missing, the whole VirtIO driver package is installed instead: the network of the VM may drop for a while, and a restart may be needed. The VM is not restarted from here.");
        }
        ui.label("That site publishes no checksum: the VM must receive the same file this PC downloads.");
    }
    if o.proxmox && o.vm.agent == crate::model::GuestAgent::Disabled {
        ui.label("The guest agent option of the VM is turned on too: it works after the VM is shut down and started again.");
    }
    ui.add_space(4.0);
    crate::ui::theme::checkbox(ui, &mut o.take_snapshot, "Take a snapshot of the disks first").on_hover_text("The only way back if Windows does not start with the new drivers. Delete it when all is well");
}

/// `state`: the pool of the VM; `remotes`: connections with the login they use (inherited too).
pub fn render(ctx: &egui::Context, dlg: &mut GuestAgentDialog, state: &ClusterState, remotes: &[RemoteConnection], creds: &[RemoteConnection]) -> AgentAction {
    let Some(o) = dlg.0.as_mut() else { return AgentAction::None };
    let mut action = AgentAction::None;
    let windows = is_windows(&o.vm);
    let linked = |p: RemoteProtocol| remotes.iter().find(|r| r.vm_uuid == o.vm_key && r.protocol == p).map(|r| r.with_inherited(creds));
    let login = if windows {
        linked(RemoteProtocol::Rdp).or_else(|| linked(RemoteProtocol::Ssh).filter(|(c, _)| !c.password.is_empty()))
    } else {
        linked(RemoteProtocol::Ssh)
    };

    // Windows, checks passed: agent option (Proxmox), snapshot, then the installation goes on
    if o.job.as_ref().is_some_and(|j| j.state() == JobState::Checked) {
        if let Some(act) = before_windows_install(o, state) {
            return act;
        }
    }
    let status = o.job.as_ref().map(|j| j.state());

    // The distribution has no package: once, from the ISO
    if status == Some(JobState::NeedIso) {
        let next = if o.iso_tried { Err("The guest tools ISO did not work.".to_string()) } else { tools_iso(state, &o.vm.opaque_ref) };
        match (next, &login) {
            (Ok((vbd_ref, vdi_ref)), Some((c, _))) => {
                o.iso_tried = true;
                o.iso_drive = Some(vbd_ref.clone());
                run(o, c, Mode::Iso);
                return AgentAction::InsertIso { slot: o.slot, vbd_ref, vdi_ref };
            }
            (next, _) => {
                let e = next.err().unwrap_or_else(|| "The SSH connection of this VM is gone from Remote.".into());
                if let Some(mut s) = o.job.as_ref().and_then(|j| j.state.lock().ok()) {
                    *s = JobState::Done(Err(e));
                }
            }
        }
    }
    if let Some(JobState::Done(r)) = &status {
        if let Some(vbd_ref) = o.iso_drive.take() {
            return AgentAction::EjectIso { slot: o.slot, vbd_ref };
        }
        if !o.reported {
            o.reported = true;
            action = AgentAction::Finished { vm: o.vm.name_label.clone(), result: r.clone() };
        }
    }

    let busy = matches!(status, Some(JobState::Running(_) | JobState::NeedIso | JobState::Checked));
    if busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    let agent = if o.proxmox { "QEMU guest agent" } else { "XCP-ng guest tools" };
    let gray = crate::ui::theme::map(Color32::GRAY);
    let mut open = true;
    let mut close = false;
    let mut start = false;
    egui::Window::new(format!("{} the {}", if o.update { "Update" } else { "Install" }, agent))
        .id(egui::Id::new("guest_agent_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_max_width(620.0);
            ui.label(RichText::new(&o.vm.name_label).bold().size(15.0));
            ui.label(RichText::new(&o.vm.os_name).color(gray));
            ui.add_space(6.0);
            if windows && !o.proxmox && o.vm.vendor_device {
                ui.label("Windows Update manages the Citrix drivers of this VM, and the XCP-ng tools cannot be installed over them. Turn off \"Manage Citrix PV drivers via Windows Update\" in the VM settings of Xen Orchestra, remove the Citrix drivers and restart the VM first.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Official instructions").clicked() {
                        action = AgentAction::OpenUrl(WINDOWS_XCP);
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                return;
            }
            let Some((c, from)) = &login else {
                ui.label(format!("The installation uses the {} login of this VM in the Remote tab, and there is none yet.", if windows { "Remote Desktop" } else { "SSH" }));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Add the login...").clicked() {
                        action = AgentAction::AddLogin(Box::new(o.vm.clone()), if windows { RemoteProtocol::Rdp } else { RemoteProtocol::Ssh });
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                return;
            };
            egui::Grid::new("guest_agent_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new("Machine:").color(gray));
                ui.label(if windows { format!("{} (WinRM)", c.host) } else { format!("{}:{} (SSH)", c.host, c.port()) });
                ui.end_row();
                ui.label(RichText::new("Account:").color(gray));
                let user = if windows && !c.domain.is_empty() && !c.username.contains(['\\', '@']) { format!("{}\\{}", c.domain, c.username) } else { c.username.clone() };
                ui.label(match from {
                    Some(f) => format!("{} (from folder {})", user, f),
                    None => user,
                });
                ui.end_row();
            });
            if status.is_none() {
                ui.add_space(6.0);
                let latest = crate::agents::latest();
                if o.update {
                    if let Some(Problem::Outdated(t)) = problem(&o.vm, o.proxmox) {
                        ui.label(format!("{}.", t));
                    }
                    if misses_enx(&o.vm, o.proxmox) {
                        ui.label("This version does not report the address of network cards named enX0.");
                    }
                }
                if windows {
                    windows_notes(ui, o, &latest);
                } else {
                    linux_notes(ui, o, agent, &packages(&latest).0);
                }
            }
            if let Some(j) = &o.job {
                ui.add_space(6.0);
                let log = j.log.lock().map(|l| l.clone()).unwrap_or_default();
                egui::ScrollArea::vertical().max_height(240.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                    ui.label(RichText::new(log).monospace().size(11.0));
                });
            }
            ui.add_space(6.0);
            let mut untrusted = None;
            match &status {
                Some(JobState::Running(s)) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(s);
                    });
                }
                Some(JobState::Checked) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("The VM can be updated. Taking a snapshot of the disks...");
                    });
                }
                Some(JobState::Done(Ok(s))) => {
                    ui.colored_label(crate::ui::theme::rgb(20, 140, 60), s);
                }
                Some(JobState::Done(Err(e))) => {
                    untrusted = crate::net::parse_untrusted(e);
                    let text = match &untrusted {
                        Some((key, _)) => format!("The identity of {} is not trusted yet: verify its fingerprint, then try again.", key),
                        None => e.clone(),
                    };
                    ui.colored_label(crate::ui::theme::rgb(200, 40, 40), text);
                }
                _ => {}
            }
            if windows && matches!(status, Some(JobState::Done(Err(_)))) && !o.snapshot_done {
                crate::ui::theme::checkbox(ui, &mut o.take_snapshot, "Take a snapshot of the disks first");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                match &status {
                    None if c.host.trim().is_empty() => {
                        ui.colored_label(crate::ui::theme::rgb(200, 40, 40), "The connection has no address: edit it in Remote.");
                    }
                    None if c.username.trim().is_empty() => {
                        ui.colored_label(crate::ui::theme::rgb(200, 40, 40), "The connection has no user name: edit it in Remote.");
                    }
                    None if windows && c.password.is_empty() => {
                        ui.colored_label(crate::ui::theme::rgb(200, 40, 40), "The connection has no password: edit it in Remote.");
                    }
                    None => start = ui.button(RichText::new(if o.update { "Update" } else { "Install" }).bold()).clicked(),
                    Some(JobState::Done(Err(_))) => {
                        if let Some((key, fingerprint)) = untrusted {
                            if ui.button("Verify fingerprint...").clicked() {
                                action = AgentAction::TrustHost { key, fingerprint };
                            }
                        }
                        start = ui.button("Try again").clicked();
                    }
                    _ => {}
                }
                if windows && !busy {
                    if ui.button("Open the console").on_hover_text("To install by hand").clicked() {
                        action = AgentAction::OpenConsole { slot: o.slot, vm_ref: o.vm.opaque_ref.clone() };
                        close = true;
                    }
                    if ui.button("Official instructions").clicked() {
                        action = AgentAction::OpenUrl(if o.proxmox { WINDOWS_PVE } else { WINDOWS_XCP });
                    }
                }
                if !busy && ui.button(if status.is_none() { "Cancel" } else { "Close" }).clicked() {
                    close = true;
                }
            });
        });
    if start {
        if let Some((c, _)) = &login {
            o.job = None;
            (o.iso_tried, o.reported) = (false, false);
            if windows {
                run_windows(o, c);
            } else {
                run(o, c, if o.update { Mode::Update } else { Mode::Install });
            }
            if !windows && o.proxmox && o.vm.agent == crate::model::GuestAgent::Disabled {
                return AgentAction::EnableOption { slot: o.slot, vm_ref: o.vm.opaque_ref.clone() };
            }
        }
    }
    // An installation under way keeps its window: closing it would hide the outcome
    if close || (!open && !busy) {
        dlg.0 = None;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_is_valid_shell_and_checks_the_machine() {
        for (proxmox, mode) in [(false, Mode::Install), (false, Mode::Iso), (false, Mode::Update), (true, Mode::Install)] {
            let s = script(proxmox, &["aa:bb:cc:00:11:22".into(), "$(reboot)".into()], mode, &packages(&Latest::default()));
            assert!(s.contains("for m in aa:bb:cc:00:11:22; do"), "only real MAC addresses reach the shell");
            let package = if proxmox { "qemu-guest-agent" } else { "xe-guest-utilities-latest" };
            assert!(s.contains(&format!("dnf install -y {};", package)) && s.contains(&format!("yum install -y {};", package)));
            #[cfg(unix)]
            {
                let run = |script: &str| std::process::Command::new("sh").args(["-n", "-c", script]).status().unwrap().success();
                assert!(run(&s), "{}", s);
                assert!(run(&remote_command(&s)));
            }
        }
    }

    fn running(windows: bool) -> VmRecord {
        let mut vm = ClusterState::mock_cluster().vms.into_iter().find(|v| v.power_state == crate::model::VmPowerState::Running && is_windows(v) == windows).unwrap();
        vm.uptime_seconds = 9000;
        vm
    }

    fn known() -> Latest {
        let r = |v: &str| Some(crate::agents::Release { version: v.into(), files: vec![] });
        Latest {
            xe_linux: r("10.0.0"),
            xcp_windows: r("9.2.445"),
            qga_windows: r("110.2.3"),
            virtio_windows: r("0.1.302"),
            distro: [("debian:12".to_string(), "1:7.2+dfsg-7+deb12u18".to_string()), ("rocky:9".to_string(), "10.1.0".to_string())].into(),
        }
    }

    #[test]
    fn problems_of_the_agent() {
        use crate::model::{GuestAgent as A, VmPowerState};
        let mut vm = running(false);
        let none = Latest::default();
        let mut check = |agent: A, proxmox: bool| {
            vm.agent = agent;
            problem_with(&vm, proxmox, &none)
        };
        assert!(matches!(check(A::Missing, false), Some(Problem::Absent(_))));
        assert!(matches!(check(A::NoAnswer, true), Some(Problem::Absent(_))));
        assert!(matches!(check(A::Disabled, true), Some(Problem::Absent(_))));
        assert!(matches!(check(A::Running("7.4.50-1".into()), false), Some(Problem::Outdated(_))));
        assert_eq!(check(A::Running("7.30.0-7".into()), false), None, "it reports its address, and the latest version is not known");
        assert_eq!(check(A::Running("1.0.0-proto-0.4.0".into()), false), None, "xen-guest-agent has its own numbers");
        assert_eq!(check(A::Running(String::new()), true), None);
        assert_eq!(check(A::Unknown, false), None);
        let address = std::mem::take(&mut vm.ip_address);
        vm.agent = A::Running("7.30.0-7".into());
        assert!(matches!(problem_with(&vm, false, &none), Some(Problem::Outdated(_))));
        vm.ip_address = address;
        vm.agent = A::Missing;
        vm.uptime_seconds = 30;
        assert_eq!(problem_with(&vm, false, &none), None, "just started");
        vm.uptime_seconds = 9000;
        vm.power_state = VmPowerState::Halted;
        assert_eq!(problem_with(&vm, false, &none), None, "not running");
    }

    #[test]
    fn compared_with_the_official_version() {
        use crate::model::GuestAgent as A;
        let old = |vm: &VmRecord, proxmox: bool| match problem_with(vm, proxmox, &known()) {
            Some(Problem::Outdated(t)) => Some(t),
            None => None,
            p => panic!("{:?}", p),
        };
        let with = |windows: bool, version: &str| VmRecord { agent: A::Running(version.into()), ..running(windows) };
        // XCP-ng, Linux
        assert_eq!(old(&with(false, "7.30.0-7"), false).unwrap(), "Guest tools outdated (version 7.30.0-7, latest 10.0.0)");
        assert_eq!(old(&with(false, "10.0.0-1"), false), None);
        assert_eq!(old(&with(false, "1.0.0-proto-0.4.0"), false), None);
        assert_eq!(old(&VmRecord { os_name: "Alpine Linux v3.22".into(), ..with(false, "8.4.0") }, false), None, "no official package for it");
        // XCP-ng, Windows
        assert!(old(&with(true, "9.1.200-0"), false).is_some());
        assert!(old(&with(true, "8.2.2-200"), false).is_some());
        assert_eq!(old(&with(true, "9.2.445-0"), false), None);
        assert_eq!(old(&with(true, "9.3.1-20"), false), None, "XenServer tools");
        assert_eq!(old(&with(true, "7.2.0-1555"), false), None, "Citrix tools");
        assert_eq!(old(&VmRecord { vendor_device: true, ..with(true, "9.1.200-0") }, false), None);
        // Proxmox
        assert!(old(&with(true, "109.1.0"), true).is_some());
        assert_eq!(old(&with(true, "110.2.3"), true), None);
        let on = |distro: &str, v: &str| VmRecord { agent_distro: distro.into(), ..with(false, v) };
        assert_eq!(old(&on("debian:12", "7.2.22"), true), None, "the one of its distribution");
        assert_eq!(old(&on("rocky:9", "9.1.0"), true).unwrap(), "QEMU guest agent outdated (version 9.1.0, its distribution has 10.1.0)");
        assert_eq!(old(&on("slackware:15", "2.0.0"), true), None, "not known: no mark");
        assert_eq!(old(&on("", "2.0.0"), true), None);
    }

    #[test]
    fn waits_for_the_snapshot() {
        let mut st = ClusterState::mock_cluster();
        st.push_event("t", "ERROR", "x", "Snapshot of qemu:1 failed: old".into());
        let (before, t) = (snapshot_errors(&st), std::time::Instant::now());
        assert_eq!(snapshot_state(&st, "before-1", t, before), None);
        st.push_event("t", "INFO", "x", "Snapshot of qemu:1 completed: before-1".into());
        assert_eq!(snapshot_state(&st, "before-1", t, before), Some(Ok(())));
        st.push_event("t", "ERROR", "xenapi", "VM.snapshot failed: SR_FULL".into());
        assert!(matches!(snapshot_state(&st, "before-2", t, before), Some(Err(_))));
    }

    #[test]
    fn windows_steps_before_the_installation() {
        let mut st = ClusterState::mock_cluster();
        let vm = VmRecord { agent: crate::model::GuestAgent::Disabled, ..running(true) };
        let start = |st: &ClusterState, take: bool| {
            let mut d = GuestAgentDialog::default();
            d.open(1, st, &vm);
            let mut o = d.0.unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            (o.proxmox, o.take_snapshot, o.go) = (true, take, Some(tx));
            (o, rx)
        };
        // the option also without a snapshot
        let (mut o, rx) = start(&st, false);
        assert!(matches!(before_windows_install(&mut o, &st), Some(AgentAction::EnableOption { .. })));
        assert!(before_windows_install(&mut o, &st).is_none());
        assert_eq!(rx.try_recv().unwrap(), Ok(()));
        // with a snapshot: one only, and the installation waits for it
        let (mut o, rx) = start(&st, true);
        assert!(matches!(before_windows_install(&mut o, &st), Some(AgentAction::EnableOption { .. })));
        let Some(AgentAction::Snapshot { name, .. }) = before_windows_install(&mut o, &st) else { panic!("snapshot") };
        assert!(before_windows_install(&mut o, &st).is_none());
        assert!(rx.try_recv().is_err());
        st.push_event("t", "INFO", "x", format!("Snapshot of qemu:1 completed: {}", name));
        assert!(before_windows_install(&mut o, &st).is_none());
        assert_eq!(rx.try_recv().unwrap(), Ok(()));
        assert!(o.snapshot_done);
        // a failed snapshot stops it
        st.events.clear(); // same second, same snapshot name as above
        let (mut o, rx) = start(&st, true);
        o.option_enabled = true;
        before_windows_install(&mut o, &st);
        st.push_event("t", "ERROR", "x", "Snapshot of qemu:1 failed: full".into());
        before_windows_install(&mut o, &st);
        assert!(rx.try_recv().unwrap().is_err() && !o.snapshot_done);
    }

    #[test]
    fn packages_come_from_the_latest_release() {
        let sha = "c".repeat(64);
        let names = ["xe-guest-utilities_11.0.0-1_amd64.deb", "xe-guest-utilities_11.0.0-1_i386.deb", "xe-guest-utilities-11.0.0-1.x86_64.rpm", "xe-guest-utilities-xenstore-11.0.0-1.x86_64.rpm"];
        let file = |n: &&str| crate::agents::File { name: n.to_string(), url: format!("https://github.com/x/releases/download/v11.0.0/{}", n), sha256: Some(sha.clone()) };
        let mut l = Latest { xe_linux: Some(crate::agents::Release { version: "11.0.0".into(), files: names.iter().map(file).collect() }), ..Default::default() };
        let s = script(false, &["aa:bb:cc:00:11:22".into()], Mode::Install, &packages(&l));
        assert!(s.contains("download/v11.0.0/$1") && names.iter().all(|n| s.contains(n)) && s.contains(&sha));
        l.xe_linux.as_mut().unwrap().files.pop();
        assert_eq!(packages(&l).0, "10.0.0", "incomplete release: the known one");
    }

    #[test]
    fn outcomes() {
        assert_eq!(outcome(EXIT_NO_PACKAGE, false, Mode::Install), JobState::NeedIso);
        assert!(matches!(outcome(EXIT_NO_PACKAGE, false, Mode::Iso), JobState::Done(Err(_))));
        assert!(matches!(outcome(EXIT_NO_PACKAGE, true, Mode::Install), JobState::Done(Err(_))));
        assert!(matches!(outcome(0, true, Mode::Install), JobState::Done(Ok(_))));
        assert!(matches!(outcome(EXIT_OTHER_MACHINE, false, Mode::Update), JobState::Done(Err(_))));
        assert_eq!(clean("\u{1b}[1;32mok\u{1b}[0m\r\n10%\r20%"), "ok\n10%\n20%");
    }

    /// Against a real sshd: IHC_AGENT_TEST="host:port:user:password:mac" (IHC_AGENT_PVE=1: QEMU agent,
    /// IHC_AGENT_UPDATE=1: update).
    #[test]
    #[ignore]
    fn live_install() {
        let spec = std::env::var("IHC_AGENT_TEST").expect("IHC_AGENT_TEST");
        let v: Vec<&str> = spec.splitn(5, ':').collect();
        let kh = std::env::temp_dir().join(format!("ihc_agent_kh_{}.json", std::process::id()));
        crate::net::set_test_known_hosts(Some(kh.clone()));
        let proxmox = std::env::var("IHC_AGENT_PVE").is_ok();
        let c = RemoteConnection { host: v[0].into(), port: v[1].parse().unwrap(), username: v[2].into(), password: v[3].into(), protocol: RemoteProtocol::Ssh, ..Default::default() };
        let go = || {
            let log = Arc::new(Mutex::new(String::new()));
            let l = log.clone();
            let stdin = if v[2] == "root" { vec![] } else { format!("{}\n", v[3]).into_bytes() };
            let r = crate::ssh::exec(target(&c), remote_command(&script(proxmox, &[v[4].into()], if std::env::var("IHC_AGENT_UPDATE").is_ok() { Mode::Update } else { Mode::Install }, &packages(&Latest::default()))), stdin, std::time::Duration::from_secs(240), move |b| l.lock().unwrap().push_str(&clean(&String::from_utf8_lossy(b))));
            let log = log.lock().unwrap().clone();
            (r, log)
        };
        let (r, _) = go();
        let (k, fp) = crate::net::parse_untrusted(&r.unwrap_err()).expect("asks for the host key first");
        crate::net::trust_fingerprint(&k, &fp).unwrap();
        let (r, log) = go();
        println!("RESULT {:?}\n--- last lines", r);
        for l in log.lines().rev().take(6).collect::<Vec<_>>().iter().rev() {
            println!("{}", l);
        }
        assert!(!log.contains(v[3]), "the password must not be in the output");
        crate::net::set_test_known_hosts(None);
        let _ = std::fs::remove_file(&kh);
    }
}
