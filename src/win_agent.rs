//! Guest agent installation in a Windows VM, over WinRM with the login of its Remote connection.
//!
//! The installers replace the network driver, so the connection drops half way. Each step is a
//! short command; the installer itself runs as a scheduled task of the VM, and its outcome is
//! read back from a file once the VM answers again. The VM is never restarted from here.

use std::time::{Duration, Instant};

use winrm_rs::blocking::BlockingClient;
use winrm_rs::{AuthMethod, EncryptionMode, WinrmClient, WinrmConfig, WinrmCredentials, WinrmError};

use crate::agents::{File, Latest};

#[derive(Clone)]
pub struct Target {
    pub host: String,
    pub username: String,
    pub password: String,
    pub domain: String,
}

pub struct Session {
    client: BlockingClient,
    host: String,
}

/// (user, domain) for NTLM: "DOMAIN\user", "user@domain" (kept whole) or the domain field.
fn split_login(username: &str, domain: &str) -> (String, String) {
    let u = username.trim();
    match u.split_once('\\') {
        // ".\user": a local account
        Some((d, user)) => (user.to_string(), if d == "." { String::new() } else { d.to_string() }),
        None if u.contains('@') => (u.to_string(), String::new()),
        None => (u.to_string(), domain.trim().to_string()),
    }
}

/// Longer scripts would go through the standard input of PowerShell, where a failed line does not
/// stop the following ones.
const MAX_COMMAND: usize = 2950;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Failure {
    Command,
    Login,
    Connection,
}

fn explain(e: &WinrmError) -> String {
    match e {
        WinrmError::AuthRejected(_) => "Windows refused this login over WinRM. It must be an administrator allowed to connect remotely: a domain administrator, or the built-in Administrator account.".into(),
        e => e.to_string(),
    }
}

/// The certificate of an HTTPS listener, checked like the other ones: pinned, or shown to the user.
fn pinned_certificate(host: &str, tcp: std::net::TcpStream) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let tls = native_tls::TlsConnector::builder().danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true).build().map_err(|e| e.to_string())?;
    let s = tls.connect(host, tcp).map_err(|e| format!("TLS handshake failed with {}: {}", host, e))?;
    let der = s.peer_certificate().map_err(|e| e.to_string())?.ok_or("no certificate")?.to_der().map_err(|e| e.to_string())?;
    crate::net::verify_pin(host, 5986, &der)?;
    Ok(Sha256::digest(&der).iter().map(|b| format!("{:02x}", b)).collect())
}

impl Session {
    /// HTTPS (5986) when there is a listener, else HTTP (5985) with every message encrypted by NTLM.
    pub fn open(t: &Target) -> Result<Session, String> {
        let wait = Duration::from_secs(5);
        let (user, domain) = split_login(&t.username, &t.domain);
        let credentials = WinrmCredentials::new(user, t.password.clone(), domain);
        let https = crate::net::tcp_connect(&t.host, 5986, wait).ok();
        let tls = https.is_some();
        let mut cfg = if tls { WinrmConfig::https() } else { WinrmConfig::http() };
        cfg.auth_method = AuthMethod::Ntlm;
        cfg.encryption = EncryptionMode::Always;
        // A wrong password is sent once: repeating it would lock the account
        cfg.max_retries = 0;
        cfg.connect_timeout_secs = 15;
        let mut b = WinrmClient::builder(cfg).credentials(credentials);
        if let Some(tcp) = https {
            tcp.set_read_timeout(Some(Duration::from_secs(15))).ok();
            b = b.pin_server_certificate_sha256(&pinned_certificate(&t.host, tcp)?);
        } else {
            crate::net::tcp_connect(&t.host, 5985, wait).map_err(|_| {
                format!("{} does not accept remote commands (WinRM, ports 5985 and 5986). To turn it on, run in the VM as administrator:\nEnable-PSRemoting -Force\nOr install by hand, from the console.", t.host)
            })?;
        }
        let client = b.build().map_err(|e| explain(&e))?;
        Ok(Session { client: BlockingClient::from_async(client), host: t.host.clone() })
    }

    fn powershell(&self, script: &str, secs: u64) -> Result<String, (String, Failure)> {
        if script.len() > MAX_COMMAND {
            return Err(("internal error: command too long".into(), Failure::Command));
        }
        match self.client.run_powershell_with_timeout(&self.host, script, Duration::from_secs(secs)) {
            Ok(o) if o.exit_code == 0 => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
            Ok(o) => Err((format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string(), Failure::Command)),
            Err(e) => {
                let kind = match e {
                    WinrmError::AuthRejected(_) => Failure::Login,
                    WinrmError::Config(_) => Failure::Command,
                    _ => Failure::Connection,
                };
                Err((explain(&e), kind))
            }
        }
    }
}

// ---------------------------------------------------------------- what is in the VM

/// The two product families are the ones the installer of the XCP-ng tools refuses to go over.
const PREFLIGHT: &str = r#"$ErrorActionPreference = 'Stop'
$me = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
"admin=$($me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))"
"arch=$((Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment').PROCESSOR_ARCHITECTURE)"
"build=$((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').CurrentBuildNumber)"
"net=$((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full' -ErrorAction SilentlyContinue).Release)"
"vioserial=$(Test-Path 'HKLM:\SYSTEM\CurrentControlSet\Services\VirtioSerial')"
try {
  $wi = New-Object -ComObject WindowsInstaller.Installer
  "citrix=$(@($wi.RelatedProducts('{AF9B2559-3E91-4206-98C2-F560009FF7F1}')).Count)"
  "old=$(@($wi.RelatedProducts('{48E5492C-6843-452E-97A2-A5FE2D24B141}')).Count)"
} catch { }
Get-WmiObject Win32_NetworkAdapter | Where-Object { $_.MACAddress } | ForEach-Object { "mac=$($_.MACAddress)" }
Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
  Where-Object { $_.DisplayName -match 'XCP-ng|XenServer|Citrix|Xen .*(PV|Tools)|QEMU|virtio' } | ForEach-Object { "product=$($_.DisplayName)|$($_.DisplayVersion)" }
exit 0
"#;

#[derive(Debug, Default, PartialEq)]
struct Found {
    admin: bool,
    x64: bool,
    build: u32,
    net: u32,
    vioserial: bool,
    /// Tools the installer of XCP-ng does not go over
    citrix: bool,
    old: bool,
    macs: Vec<String>,
    products: Vec<(String, String)>,
}

fn parse_found(out: &str) -> Found {
    let mut f = Found::default();
    for (k, v) in out.lines().filter_map(|l| l.trim().split_once('=')) {
        match k {
            "admin" => f.admin = v == "True",
            "arch" => f.x64 = v == "AMD64",
            "build" => f.build = v.parse().unwrap_or(0),
            "net" => f.net = v.parse().unwrap_or(0),
            "vioserial" => f.vioserial = v == "True",
            "citrix" => f.citrix = v != "0",
            "old" => f.old = v != "0",
            "mac" => f.macs.push(v.to_ascii_lowercase()),
            "product" => {
                let (n, ver) = v.rsplit_once('|').unwrap_or((v, ""));
                f.products.push((n.to_string(), ver.to_string()));
            }
            _ => {}
        }
    }
    f
}

/// Why nothing can be installed (`None`: go on). Nothing has been changed yet.
fn refuse(f: &Found, proxmox: bool, macs: &[String]) -> Option<String> {
    if !f.macs.iter().any(|m| macs.contains(m)) {
        return Some("Stopped, nothing was changed: the machine that answers at this address is not this VM (no network card in common). Check the address in Remote.".into());
    }
    if !f.admin {
        return Some("This account has no administrator rights over the network. Use a domain administrator, or the built-in Administrator account.".into());
    }
    if !f.x64 {
        return Some("Only 64-bit Windows is supported.".into());
    }
    if proxmox {
        return None;
    }
    if f.build < 14393 {
        return Some("The current XCP-ng Windows Guest Tools need Windows 10 1607 / Windows Server 2016 or later.".into());
    }
    if f.net < 394_802 {
        return Some("The XCP-ng Windows Guest Tools need .NET Framework 4.6.2 or later: install it first.".into());
    }
    if let Some((n, v)) = f.products.iter().find(|(n, _)| n.contains("Citrix") && !n.contains("Workspace") && !n.contains("Receiver") || n.contains("XenServer")) {
        return Some(format!("{} {} is installed: the XCP-ng tools cannot go over it. Remove it first (XenClean, see the official instructions), or keep it and update it from XenServer.", n, v));
    }
    if f.citrix || f.old {
        let what = if f.citrix { "Citrix" } else { "old Xen" };
        return Some(format!("The {} drivers installed in this VM must be removed first: the current XCP-ng tools do not go over them. Use XenClean, see the official instructions.", what));
    }
    if f.products.iter().any(|(n, v)| n.contains("XCP-ng") && v.starts_with("9.2.350")) {
        return Some("Version 9.2.350 cannot be updated directly: install XenTools-fix-9.2.351.msp first (release 9.2.385 of github.com/xcp-ng/win-pv-drivers).".into());
    }
    None
}

// ---------------------------------------------------------------- installation

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// XenTools-x64.msi inside the ZIP of the release, signed
    XcpZip,
    /// QEMU guest agent MSI
    QgaMsi,
    /// VirtIO drivers and agent
    VirtioExe,
}

/// The script of the scheduled task. It writes `progress.txt`, then `result.txt` with the exit
/// code of the installer or a word.
fn install_script(kind: Kind, file: &File, sha256: &str) -> Result<String, String> {
    let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "._-:/~".contains(c));
    if !file.url.starts_with("https://") || !ok(&file.url) || !ok(&file.name) || !crate::agents::is_sha256(sha256) {
        return Err("Unexpected address or checksum of the package: nothing was installed.".into());
    }
    let run = match kind {
        Kind::XcpZip => {
            r#"Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zip = [IO.Compression.ZipFile]::OpenRead($file)
  $entry = @($zip.Entries | Where-Object { $_.FullName -match '(^|[\\/])XenTools-x64\.msi$' })
  if ($entry.Count -ne 1) { Say 'XenTools-x64.msi not found in the package.'; Finish 'package' }
  $msi = "$dir\XenTools-x64.msi"
  [IO.Compression.ZipFileExtensions]::ExtractToFile($entry[0], $msi)
  $zip.Dispose()
  $sig = Get-AuthenticodeSignature $msi
  if ($sig.Status -ne 'Valid') { Say "Signature of the installer: $($sig.Status)"; Finish 'signature' }
  Say "Signed by $($sig.SignerCertificate.Subject)"
  Say 'Installing. The network of the VM goes away for a while...'
  $p = Start-Process msiexec.exe -ArgumentList '/i', "`"$msi`"", '/qn', '/norestart', '/l*vx', "`"$dir\install.log`"" -Wait -PassThru"#
        }
        Kind::QgaMsi => {
            r#"Say 'Installing...'
  $p = Start-Process msiexec.exe -ArgumentList '/i', "`"$file`"", '/qn', '/norestart', '/l*vx', "`"$dir\install.log`"" -Wait -PassThru"#
        }
        Kind::VirtioExe => {
            r#"Say 'Installing drivers and agent. The network of the VM may go away for a while...'
  $p = Start-Process $file -ArgumentList '/install', '/quiet', '/norestart', '/log', "`"$dir\install.log`"" -Wait -PassThru"#
        }
    };
    let service = if kind == Kind::XcpZip { "" } else { "\n  Get-Service 'QEMU-GA' -ErrorAction SilentlyContinue | Where-Object { $_.Status -ne 'Running' } | Start-Service -ErrorAction SilentlyContinue" };
    Ok(format!(
        r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
function Say($t) {{ Add-Content -Path "$dir\progress.txt" -Value $t -Encoding UTF8 }}
function Finish($c) {{
  [IO.File]::WriteAllText("$dir\result.tmp", "$c")
  Move-Item "$dir\result.tmp" "$dir\result.txt"
  exit
}}
try {{
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
  $file = "$dir\{name}"
  Say 'Downloading {name}'
  Invoke-WebRequest -UseBasicParsing -Uri '{url}' -OutFile $file
  if ((Get-FileHash $file -Algorithm SHA256).Hash -ne '{sha}') {{ Say 'Wrong checksum: file discarded.'; Finish 'checksum' }}
  {run}
  $code = $p.ExitCode
  if (0, 3010, 1641 -notcontains $code) {{
    Select-String -Path "$dir\install.log" -Pattern 'Product: .+ -- (.+)$', 'Error \d+[.:] .+$' -ErrorAction SilentlyContinue |
      ForEach-Object {{ $_.Matches[0].Value }} | Select-Object -Unique -Last 6 | ForEach-Object {{ Say $_ }}
  }}{service}
  Finish $code
}} catch {{
  Say $_.Exception.Message
  Finish 'error'
}}
"#,
        name = file.name,
        url = file.url,
        sha = sha256,
    ))
}

/// Writes the script where only administrators can (it runs as SYSTEM) and starts it as a task.
fn start_script(id: &str, install: &str) -> String {
    use base64::Engine;
    use std::io::Write;
    // BOM: Windows PowerShell reads the file as UTF-8. Compressed: the whole command must fit in
    // MAX_COMMAND.
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = z.write_all(&[b"\xef\xbb\xbf", install.as_bytes()].concat());
    let b64 = base64::engine::general_purpose::STANDARD.encode(z.finish().unwrap_or_default());
    format!(
        r#"$ErrorActionPreference = 'Stop'
$dir = "$env:SystemRoot\Temp\{id}"
New-Item -ItemType Directory -Path $dir | Out-Null
& icacls.exe $dir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
if ($LASTEXITCODE -ne 0) {{ Write-Output 'Cannot protect the working folder.'; exit 1 }}
if (@(Get-ChildItem $dir -Force).Count -ne 0) {{ Write-Output 'The working folder is not empty.'; exit 1 }}
$gz = New-Object IO.Compression.GzipStream((New-Object IO.MemoryStream(,[Convert]::FromBase64String('{b64}'))), [IO.Compression.CompressionMode]::Decompress)
$out = [IO.File]::Create("$dir\install.ps1")
$gz.CopyTo($out)
$out.Close()
$action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -Argument "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$dir\install.ps1`""
$who = New-ScheduledTaskPrincipal -UserId 'S-1-5-18' -LogonType ServiceAccount -RunLevel Highest
$how = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 1)
Register-ScheduledTask -TaskName '{id}' -Action $action -Principal $who -Settings $how | Out-Null
Start-ScheduledTask -TaskName '{id}'
exit 0
"#
    )
}

fn poll_script(id: &str) -> String {
    format!(
        r#"[Console]::OutputEncoding = [Text.Encoding]::UTF8
$dir = "$env:SystemRoot\Temp\{id}"
if (Test-Path "$dir\progress.txt") {{ Get-Content "$dir\progress.txt" -Encoding UTF8 }}
if (Test-Path "$dir\result.txt") {{ '##RESULT=' + (Get-Content "$dir\result.txt") }}
exit 0
"#
    )
}

/// Removes task and folder; the installer log stays in Windows\Temp when asked.
fn clean_script(id: &str, keep_log: bool) -> String {
    format!(
        r#"$dir = "$env:SystemRoot\Temp\{id}"
Unregister-ScheduledTask -TaskName '{id}' -Confirm:$false -ErrorAction SilentlyContinue
{keep}Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
exit 0
"#,
        keep = if keep_log { format!("Copy-Item \"$dir\\install.log\" \"$env:SystemRoot\\Temp\\{}.log\" -ErrorAction SilentlyContinue\n", id) } else { String::new() }
    )
}

/// Outcome from the word or exit code in `result.txt`.
fn outcome(result: &str, proxmox: bool, log: &str) -> Result<String, String> {
    let restart = "Restart the VM when you can, to finish the installation.";
    match result {
        "0" if proxmox => Ok("Guest agent installed.".into()),
        "0" => Ok(format!("Guest tools installed. {}", restart)),
        "3010" | "1641" => Ok(format!("Installed. {}", restart)),
        "checksum" | "signature" | "package" => Err("The downloaded package is not the expected one: nothing was installed.".into()),
        "error" => Err("The installation stopped: see the output above.".into()),
        code => Err(format!("The installer failed (exit code {}): see the output above. Full log in the VM: C:\\Windows\\Temp\\{}.log", code, log)),
    }
}

/// What is installed: package, how, and its checksum.
fn choose(proxmox: bool, update: bool, f: &Found, latest: &Latest) -> Result<(Kind, File, String), String> {
    let missing = "The current version could not be read from the official repository: check the Internet connection and try again.";
    if !proxmox {
        let r = latest.xcp_windows.as_ref().ok_or(missing)?;
        let file = r.file("xcpng-winpv-", "-x64.zip").ok_or("The official release has no Windows package with a checksum.")?;
        let sha = file.sha256.clone().ok_or(missing)?;
        return Ok((Kind::XcpZip, file.clone(), sha));
    }
    // The agent talks through the VirtIO serial driver: without it, drivers are needed too
    let (kind, release, max) = if update || f.vioserial { (Kind::QgaMsi, &latest.qga_windows, 64 << 20) } else { (Kind::VirtioExe, &latest.virtio_windows, 128 << 20) };
    let file = release.as_ref().and_then(|r| r.files.first()).ok_or(missing)?.clone();
    // No checksum is published: the VM must get the same file this PC sees
    let bytes = crate::updater::http_get(&file.url, max)?;
    use sha2::{Digest, Sha256};
    let sha = Sha256::digest(&bytes).iter().map(|b| format!("{:02x}", b)).collect();
    Ok((kind, file, sha))
}

/// The whole installation (blocking: call it from a thread). `say` gets the text to show;
/// `ready` is called when every check has passed and nothing has been changed yet (snapshot).
pub fn install(t: &Target, proxmox: bool, update: bool, macs: &[String], latest: &Latest, say: &dyn Fn(&str), ready: &dyn Fn() -> Result<(), String>) -> Result<String, String> {
    let s = Session::open(t)?;
    let found = parse_found(&s.powershell(PREFLIGHT, 90).map_err(|(e, _)| e)?);
    if let Some(why) = refuse(&found, proxmox, macs) {
        return Err(why);
    }
    say("The VM answers. Reading the official package...");
    let (kind, file, sha) = choose(proxmox, update, &found, latest)?;
    let script = install_script(kind, &file, &sha)?;
    ready()?;
    let id = format!("ihc-agent-{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    s.powershell(&start_script(&id, &script), 90).map_err(|(e, _)| format!("The installation could not be started: {}", e))?;

    let start = Instant::now();
    let mut lost: Option<Instant> = None;
    let mut pause = 5;
    loop {
        std::thread::sleep(Duration::from_secs(pause));
        pause = 5;
        match s.powershell(&poll_script(&id), 40) {
            Ok(out) => {
                lost = None;
                let (text, result) = match out.split_once("##RESULT=") {
                    Some((t, r)) => (t, Some(r.trim().to_string())),
                    None => (out.as_str(), None),
                };
                say(text.trim_end());
                if let Some(r) = result {
                    let done = outcome(&r, proxmox, &id);
                    let _ = s.powershell(&clean_script(&id, done.is_err()), 60);
                    return done;
                }
            }
            Err((e, Failure::Command)) => return Err(format!("{}\nThe installation goes on in the VM: check it from the console.", e)),
            Err((e, kind)) => {
                // The network goes away while its driver is replaced. The login worked a moment
                // ago: a refusal means that the VM does not reach its domain controller yet.
                if kind == Failure::Login {
                    pause = 60;
                }
                let since = *lost.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(15 * 60) {
                    return Err(format!("The VM has not answered for 15 minutes ({}). The installation may have finished: check the VM from the console, and restart it if its network does not come back.", e));
                }
            }
        }
        if start.elapsed() > Duration::from_secs(40 * 60) {
            return Err("No end after 40 minutes. The installation goes on in the VM: check it from the console.".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found() -> Found {
        parse_found("admin=True\r\narch=AMD64\r\nbuild=20348\r\nnet=528449\r\nvioserial=False\r\nmac=AA:BB:CC:00:11:22\r\nproduct=XCP-ng Windows Guest Tools|9.1.200.0\r\n")
    }

    #[test]
    fn logins() {
        let l = |u: &str, d: &str| split_login(u, d);
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(l("ACME\\admin", ""), p("admin", "ACME"));
        assert_eq!(l("admin", "ACME"), p("admin", "ACME"));
        assert_eq!(l("admin@acme.lan", "ACME"), p("admin@acme.lan", ""));
        assert_eq!(l(".\\Administrator", "ACME"), p("Administrator", ""));
    }

    #[test]
    fn unsuitable_machines_are_refused() {
        let macs = vec!["aa:bb:cc:00:11:22".to_string()];
        assert_eq!(refuse(&found(), false, &macs), None);
        assert!(refuse(&found(), false, &["02:00:00:00:00:01".into()]).unwrap().contains("not this VM"));
        assert!(refuse(&found(), false, &[]).is_some(), "no address to compare: never go on");
        let with = |f: &dyn Fn(&mut Found)| {
            let mut x = found();
            f(&mut x);
            refuse(&x, false, &macs)
        };
        assert!(with(&|f| f.admin = false).unwrap().contains("administrator"));
        assert!(with(&|f| f.x64 = false).is_some());
        assert!(with(&|f| f.build = 9600).is_some());
        assert!(with(&|f| f.net = 0).is_some());
        assert!(with(&|f| f.products = vec![("XenServer VM Tools for Windows".into(), "9.4.1".into())]).unwrap().contains("XenClean"));
        assert!(with(&|f| f.products = vec![("XCP-ng Windows Guest Tools".into(), "9.2.350.0".into())]).unwrap().contains("9.2.351"));
        assert!(with(&|f| f.old = true).unwrap().contains("old Xen"));
        assert!(with(&|f| f.citrix = true).unwrap().contains("Citrix"));
        assert!(parse_found("citrix=0\nold=1").old && !parse_found("citrix=0\nold=1").citrix);
        assert_eq!(with(&|f| f.products = vec![("Citrix Workspace 2409".into(), "24".into())]), None);
    }

    fn samples() -> Vec<(&'static str, String)> {
        let sha = "ab".repeat(32);
        let f = |n: &str| File { name: n.into(), url: format!("https://example.org/a/{}", n), sha256: None };
        let zip = install_script(Kind::XcpZip, &f("x.zip"), &sha).unwrap();
        vec![
            ("preflight", PREFLIGHT.to_string()),
            ("start", start_script("ihc-agent-1", &zip)),
            ("poll", poll_script("ihc-agent-1")),
            ("clean", clean_script("ihc-agent-1", true)),
            ("zip", zip),
            ("msi", install_script(Kind::QgaMsi, &f("x.msi"), &sha).unwrap()),
            ("exe", install_script(Kind::VirtioExe, &f("x.exe"), &sha).unwrap()),
        ]
    }

    #[test]
    fn packages_with_odd_names_are_refused() {
        let sha = "ab".repeat(32);
        let f = |n: &str, u: &str| File { name: n.into(), url: u.into(), sha256: None };
        assert!(install_script(Kind::QgaMsi, &f("a.msi", "http://example.org/a.msi"), &sha).is_err());
        assert!(install_script(Kind::QgaMsi, &f("a';calc;'.msi", "https://example.org/a.msi"), &sha).is_err());
        assert!(install_script(Kind::QgaMsi, &f("a.msi", "https://example.org/a.msi'"), &sha).is_err());
        assert!(install_script(Kind::QgaMsi, &f("a.msi", "https://example.org/a.msi"), "zz").is_err());
    }

    #[test]
    fn commands_fit_in_one_command_line() {
        let (_, longest) = samples().into_iter().filter(|(n, _)| ["preflight", "start", "poll", "clean"].contains(n)).max_by_key(|(_, s)| s.len()).unwrap();
        assert!(longest.is_ascii() && longest.len() < MAX_COMMAND - 250, "room for longer names: {}", longest.len());
    }

    #[test]
    fn outcomes() {
        assert!(outcome("3010", false, "x").unwrap().contains("Restart"));
        assert!(outcome("0", true, "x").is_ok());
        assert!(outcome("1603", false, "x").unwrap_err().contains("1603"));
        assert!(outcome("checksum", false, "x").unwrap_err().contains("nothing was installed"));
    }

    /// Writes the scripts to IHC_PS_OUT, to check them with PowerShell.
    #[test]
    #[ignore]
    fn write_scripts() {
        let dir = std::path::PathBuf::from(std::env::var("IHC_PS_OUT").expect("IHC_PS_OUT"));
        for (n, s) in samples() {
            std::fs::write(dir.join(format!("{}.ps1", n)), s).unwrap();
        }
    }

    /// Whole installation against a WinRM server on 127.0.0.1:5985 that plays a VM with the
    /// address aa:bb:cc:00:11:22: IHC_WINRM_TEST="user:password".
    #[test]
    #[ignore]
    fn live_winrm() {
        let spec = std::env::var("IHC_WINRM_TEST").expect("IHC_WINRM_TEST");
        let (u, p) = spec.split_once(':').unwrap();
        let t = |p: &str| Target { host: "127.0.0.1".into(), username: u.into(), password: p.into(), domain: String::new() };
        let ready = || {
            println!("READY");
            Ok(())
        };
        println!("BAD {:?}", install(&t("wrong"), false, true, &["aa:bb:cc:00:11:22".into()], &Latest::default(), &|_| (), &ready));
        let sha = Some("ab".repeat(32));
        let file = File { name: "xcpng-winpv-9.2.445.0-Release-x64.zip".into(), url: "https://github.com/xcp-ng/win-pv-drivers/releases/download/v9.2.445/xcpng-winpv-9.2.445.0-Release-x64.zip".into(), sha256: sha };
        let latest = Latest { xcp_windows: Some(crate::agents::Release { version: "9.2.445".into(), files: vec![file] }), ..Default::default() };
        println!("OTHER {:?}", install(&t(p), false, true, &["02:00:00:00:00:01".into()], &latest, &|_| (), &ready));
        println!("GOOD {:?}", install(&t(p), false, true, &["aa:bb:cc:00:11:22".into()], &latest, &|s| println!("SAY {}", s.replace('\n', " / ")), &ready));
    }
}
