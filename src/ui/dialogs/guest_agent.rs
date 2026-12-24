//! "Install the guest agent" window: XCP-ng guest tools or QEMU guest agent, installed over SSH
//! with the login the VM has in the Remote tab; also updates XCP-ng guest tools too old to report
//! the addresses of network cards named enX0. Windows guests get guided steps instead: there
//! the tools are kernel drivers, with a restart, and nothing to undo them if the VM does not boot.

use std::sync::{Arc, Mutex};

use egui::{Color32, RichText};

use crate::config::{RemoteConnection, RemoteProtocol};
use crate::model::{ClusterState, VmRecord};
use crate::ssh::SshTarget;

/// Exit codes of the script.
const EXIT_NO_PACKAGE: u32 = 42;
const EXIT_NEEDS_POWER_CYCLE: u32 = 43;
const EXIT_NOT_ROOT: u32 = 44;
const EXIT_OTHER_MACHINE: u32 = 45;
const EXIT_NOT_RUNNING: u32 = 46;

/// Official release used when the distribution has no package, or an old one. The files are pinned:
/// the guest refuses a download with another checksum.
const RELEASE: &str = "10.0.0";
const RELEASE_URL: &str = "https://github.com/xenserver/xe-guest-utilities/releases/download/v10.0.0";
const DEB_AMD64: &str = "62fa81534a6a0e762ffe40e91fe1e2f3f4850a4270304928eb4aff647a914b13";
const DEB_I386: &str = "4f97ef982b1e7edcb94d9dbeb353fef07bcd61b0d2afa339edf04486d47d7b98";
const RPM_X64: &str = "560199b70051925c221d96f8bf0562ff9ea26734551ffcb82360e601b7ff3b92";
const RPM_XENSTORE_X64: &str = "586c8969982ce9e03203faac8a8a143b4de1f19850c98d8efa74b1a35bbb0fb4";

/// First xe-guest-utilities version that reports the addresses of cards named enX0.
pub const NAMES_ENX: (u32, u32) = (7, 31);

/// XCP-ng guest tools of a Linux VM too old for cards named enX0.
pub fn outdated(vm: &VmRecord, proxmox: bool) -> bool {
    let crate::model::GuestAgent::Running(version) = &vm.agent else { return false };
    let mut n = version.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0));
    !proxmox && !version.is_empty() && !is_windows(vm) && (n.next().unwrap_or(0), n.next().unwrap_or(0)) < NAMES_ENX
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
}

#[derive(Default)]
pub struct GuestAgentDialog(Option<Open>);

pub enum AgentAction {
    None,
    /// No SSH login for this VM yet: ask for it
    AddSsh(Box<VmRecord>),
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
            update: outdated(vm, state.is_proxmox()),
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

/// The shell script run in the guest, as root.
fn script(proxmox: bool, macs: &[String], mode: Mode) -> String {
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
installed() {{
  if command -v dpkg-query >/dev/null 2>&1; then dpkg-query -W -f '${{Version}}' xe-guest-utilities 2>/dev/null
  elif command -v rpm >/dev/null 2>&1; then rpm -q --qf '%{{VERSION}}' xe-guest-utilities 2>/dev/null
  fi
}}
too_old() {{
  v=$(installed) || return 1
  a=${{v%%.*}}; b=${{v#*.}}; b=${{b%%.*}}
  case "$a$b" in ''|*[!0-9]*) return 1;; esac
  [ "$a" -lt {enx_major} ] || {{ [ "$a" -eq {enx_major} ] && [ "$b" -lt {enx_minor} ]; }}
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
      amd64) f=xe-guest-utilities_{release}-1_amd64.deb; h={deb64};;
      i386) f=xe-guest-utilities_{release}-1_i386.deb; h={deb32};;
      *) echo "No official package for this processor."; return 1;;
    esac
    fetch "$f" "$h" && chmod 755 "$tmp" && apt-get -o DPkg::Lock::Timeout=60 -o Dpkg::Options::=--force-confnew install -y -q "$tmp/$f"
  elif command -v rpm >/dev/null 2>&1; then
    [ "$(uname -m)" = x86_64 ] || {{ echo "No official package for this processor."; return 1; }}
    f=xe-guest-utilities-{release}-1.x86_64.rpm; g=xe-guest-utilities-xenstore-{release}-1.x86_64.rpm
    fetch "$f" {rpm} && fetch "$g" {rpm_xs} || return 1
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
  else
    get_official || {{ echo "The agent was not updated."; exit 1; }}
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
if command -v apt-get >/dev/null 2>&1; then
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
if [ {proxmox} = 0 ] && ! command -v apk >/dev/null 2>&1; then
  if [ $ok != 0 ]; then
    get_official; ok=$?
  elif too_old && ls -d /sys/class/net/enX* >/dev/null 2>&1; then
    echo "The package of this system is too old for its network cards."
    get_official || echo "The older package stays: the address of the VM may be missing."
  fi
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
        enx_major = NAMES_ENX.0,
        enx_minor = NAMES_ENX.1,
        url = RELEASE_URL,
        release = RELEASE,
        deb64 = DEB_AMD64,
        deb32 = DEB_I386,
        rpm = RPM_X64,
        rpm_xs = RPM_XENSTORE_X64,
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
        0 if mode == Mode::Update => Ok("Guest agent updated and running. The address appears within a couple of minutes.".into()),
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
    let command = remote_command(&script(proxmox, &open.macs, mode));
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

/// `state`: the pool of the VM; `remotes`: connections with the login they use (inherited too).
pub fn render(ctx: &egui::Context, dlg: &mut GuestAgentDialog, state: &ClusterState, remotes: &[RemoteConnection], creds: &[RemoteConnection]) -> AgentAction {
    let Some(o) = dlg.0.as_mut() else { return AgentAction::None };
    let mut action = AgentAction::None;
    let login = remotes.iter().find(|r| r.vm_uuid == o.vm_key && r.protocol == RemoteProtocol::Ssh).map(|r| r.with_inherited(creds));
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

    let busy = matches!(status, Some(JobState::Running(_) | JobState::NeedIso));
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
            ui.label(RichText::new(&o.vm.name_label).strong().size(15.0));
            ui.label(RichText::new(&o.vm.os_name).color(gray));
            ui.add_space(6.0);
            if is_windows(&o.vm) {
                ui.label("On Windows the tools include disk and network drivers and need a restart, so they are installed by hand:");
                ui.add_space(4.0);
                let steps: [&str; 3] = if o.proxmox {
                    ["Take a snapshot of the VM.", "Put the virtio-win ISO in its CD drive and run virtio-win-guest-tools.exe.", "Turn on the guest agent option (button below), then shut the VM down and start it again."]
                } else {
                    ["Take a snapshot of the VM.", "Turn off \"Manage Citrix PV drivers via Windows Update\" in the VM settings of Xen Orchestra.", "In the VM, download the XCP-ng Windows Guest Tools, run the installer and restart."]
                };
                for (i, s) in steps.iter().enumerate() {
                    ui.label(format!("{}. {}", i + 1, s));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Open the console").on_hover_text("From there you can switch to Remote Desktop, with the login saved in Remote").clicked() {
                        action = AgentAction::OpenConsole { slot: o.slot, vm_ref: o.vm.opaque_ref.clone() };
                        close = true;
                    }
                    if ui.button("Official instructions").clicked() {
                        action = AgentAction::OpenUrl(if o.proxmox { "https://pve.proxmox.com/wiki/Windows_VirtIO_Drivers" } else { "https://docs.xcp-ng.org/vms/" });
                    }
                    if o.proxmox && ui.button("Turn on the option").clicked() {
                        action = AgentAction::EnableOption { slot: o.slot, vm_ref: o.vm.opaque_ref.clone() };
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                return;
            }
            let Some((c, from)) = &login else {
                ui.label("The installation uses the SSH login of this VM in the Remote tab, and there is none yet.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Add the SSH login...").clicked() {
                        action = AgentAction::AddSsh(Box::new(o.vm.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                return;
            };
            egui::Grid::new("guest_agent_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new("Machine:").color(gray));
                ui.label(format!("{}:{} (SSH)", c.host, c.port()));
                ui.end_row();
                ui.label(RichText::new("Account:").color(gray));
                ui.label(match from {
                    Some(f) => format!("{} (from folder {})", c.username, f),
                    None => c.username.clone(),
                });
                ui.end_row();
            });
            if status.is_none() {
                ui.add_space(6.0);
                if o.update {
                    if let crate::model::GuestAgent::Running(v) = &o.vm.agent {
                        ui.label(format!("Installed version: {}. It does not report the address of network cards named enX0.", v));
                    }
                    ui.label(format!("The VM downloads the official package {} from github.com/xenserver, checks it against the checksum known to this app, installs it and restarts the agent. The VM is not restarted.", RELEASE));
                } else {
                    ui.label(format!("The {} will be installed from the repositories of the system, enabled at boot and started. The VM is not restarted.", agent));
                }
                if o.update {
                } else if !o.proxmox {
                    ui.label(format!("If the system has no such package, or one too old for its network cards, the VM downloads the official package {} from github.com/xenserver. Last resort: the guest tools ISO of the pool, then ejected.", RELEASE));
                } else {
                    ui.label("The guest agent option of the VM is turned on too.");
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
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                match &status {
                    None if c.host.trim().is_empty() => {
                        ui.colored_label(crate::ui::theme::rgb(200, 40, 40), "The SSH connection has no address: edit it in Remote.");
                    }
                    None if c.username.trim().is_empty() => {
                        ui.colored_label(crate::ui::theme::rgb(200, 40, 40), "The SSH connection has no user name: edit it in Remote.");
                    }
                    None => start = ui.button(RichText::new(if o.update { "Update" } else { "Install" }).strong()).clicked(),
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
                if !busy && ui.button(if status.is_none() { "Cancel" } else { "Close" }).clicked() {
                    close = true;
                }
            });
        });
    if start {
        if let Some((c, _)) = &login {
            o.job = None;
            (o.iso_tried, o.reported) = (false, false);
            run(o, c, if o.update { Mode::Update } else { Mode::Install });
            if o.proxmox && o.vm.agent == crate::model::GuestAgent::Disabled {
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
            let s = script(proxmox, &["aa:bb:cc:00:11:22".into(), "$(reboot)".into()], mode);
            assert!(s.contains("for m in aa:bb:cc:00:11:22; do"), "only real MAC addresses reach the shell");
            #[cfg(unix)]
            {
                let run = |script: &str| std::process::Command::new("sh").args(["-n", "-c", script]).status().unwrap().success();
                assert!(run(&s), "{}", s);
                assert!(run(&remote_command(&s)));
            }
        }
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
            let r = crate::ssh::exec(target(&c), remote_command(&script(proxmox, &[v[4].into()], if std::env::var("IHC_AGENT_UPDATE").is_ok() { Mode::Update } else { Mode::Install })), stdin, std::time::Duration::from_secs(240), move |b| l.lock().unwrap().push_str(&clean(&String::from_utf8_lossy(b))));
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
