//! Cross-platform launchers for external tools (browser, RDP client, SSH terminal).
//!
//! Hosts, IPs and URLs shown in the UI come from the hypervisor (and VM IPs from the
//! guest agent), so they are untrusted. Every value is validated and passed as a
//! separate argv element; nothing is concatenated into a `cmd /c` or shell string.

use crate::net::{is_safe_host, is_safe_http_url};
use std::process::Command;

fn spawn(cmd: &mut Command) -> Result<(), String> {
    cmd.spawn().map(|_| ()).map_err(|e| format!("Failed to launch {:?}: {}", cmd.get_program(), e))
}

/// Open an http(s) URL in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    if !is_safe_http_url(url) {
        return Err(format!("Refused to open unsafe URL: {}", url));
    }
    #[cfg(target_os = "windows")]
    {
        // rundll32 receives the URL as a single argument, unlike `cmd /c start`,
        // which would interpret &, |, ^ ... as shell operators.
        spawn(Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]))
    }
    #[cfg(target_os = "macos")]
    {
        spawn(Command::new("open").arg(url))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        spawn(Command::new("xdg-open").arg(url))
    }
}

/// Start a Remote Desktop session to `host`.
/// Windows: mstsc. macOS: Microsoft Remote Desktop / Windows App via rdp:// URL.
/// Linux: xfreerdp3 / xfreerdp / remmina, whichever is installed.
pub fn rdp(host: &str) -> Result<(), String> {
    if !is_safe_host(host) {
        return Err(format!("Refused RDP to invalid host: {}", host));
    }
    #[cfg(target_os = "windows")]
    {
        spawn(Command::new("mstsc").arg(format!("/v:{}", host)))
    }
    #[cfg(target_os = "macos")]
    {
        spawn(Command::new("open").arg(format!("rdp://full%20address=s:{}", host)))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let attempts: [(&str, Vec<String>); 3] = [
            ("xfreerdp3", vec![format!("/v:{}", host), "/dynamic-resolution".into()]),
            ("xfreerdp", vec![format!("/v:{}", host), "/dynamic-resolution".into()]),
            ("remmina", vec!["-c".into(), format!("rdp://{}", host)]),
        ];
        let mut last = String::from("No RDP client found (install freerdp3-x11 or remmina)");
        for (bin, args) in attempts {
            match Command::new(bin).args(&args).spawn() {
                Ok(_) => return Ok(()),
                Err(e) => last = format!("{}: {}", bin, e),
            }
        }
        Err(last)
    }
}

/// Open an interactive SSH session to `user@host` in a terminal window.
pub fn ssh(user: &str, host: &str) -> Result<(), String> {
    if !is_safe_host(host) || !user.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) || user.starts_with('-') {
        return Err(format!("Refused SSH to invalid target: {}@{}", user, host));
    }
    let target = format!("{}@{}", user, host);
    #[cfg(target_os = "windows")]
    {
        // New console window running OpenSSH directly (no cmd.exe parsing of the target).
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        spawn(Command::new("ssh").args(["--", &target]).creation_flags(CREATE_NEW_CONSOLE))
    }
    #[cfg(target_os = "macos")]
    {
        // Terminal.app opens ssh:// URLs natively.
        spawn(Command::new("open").arg(format!("ssh://{}", target)))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // Each terminal gets the command as separate argv items.
        let attempts: [(&str, &[&str]); 5] = [
            ("x-terminal-emulator", &["-e", "ssh", "--"]),
            ("gnome-terminal", &["--", "ssh", "--"]),
            ("konsole", &["-e", "ssh", "--"]),
            ("xfce4-terminal", &["-x", "ssh", "--"]),
            ("xterm", &["-e", "ssh", "--"]),
        ];
        let mut last = String::from("No terminal emulator found");
        for (bin, pre) in attempts {
            match Command::new(bin).args(pre).arg(&target).spawn() {
                Ok(_) => return Ok(()),
                Err(e) => last = format!("{}: {}", bin, e),
            }
        }
        Err(last)
    }
}
