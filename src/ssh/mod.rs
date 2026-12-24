//! SSH terminal for the "Remote" tab (russh + vt100).
//!
//! The session runs on its own thread (single-threaded Tokio runtime); the
//! remote output feeds a vt100 screen that the UI paints. Host keys are
//! pinned on first use in `known_hosts.json` like TLS certificates: the first
//! connection stops and asks the user to verify the fingerprint, a later
//! change aborts the connection.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use russh::client;
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::ChannelMsg;
use tokio::sync::mpsc;

use crate::vnc::VncStatus;

/// Lines kept above the screen
const SCROLLBACK: usize = 2000;

#[derive(Clone)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub private_key: String,
    pub key_passphrase: String,
    pub cols: u16,
    pub rows: u16,
}

pub(crate) enum Input {
    Data(Vec<u8>),
    Resize(u16, u16),
}

pub struct SshSession {
    status: Arc<Mutex<VncStatus>>,
    /// Terminal screen fed by the remote output
    pub parser: Arc<Mutex<vt100::Parser>>,
    /// Bumped at every output (the UI repaints on change)
    pub version: Arc<AtomicU64>,
    tx: mpsc::UnboundedSender<Input>,
    size: Mutex<(u16, u16)>,
    running: Arc<AtomicBool>,
}

struct Handler {
    host: String,
    port: u16,
    pin_error: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            *self.pin_error.lock().unwrap_or_else(|p| p.into_inner()) = Some("SSH host certificates are not supported yet".into());
            return Ok(false);
        };
        let blob = match russh::keys::PublicKey::to_bytes(key) {
            Ok(b) => b,
            Err(e) => {
                *self.pin_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("Unreadable host key: {}", e));
                return Ok(false);
            }
        };
        match crate::net::verify_pin(&self.host, self.port, &blob) {
            Ok(()) => Ok(true),
            Err(e) => {
                *self.pin_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                Ok(false)
            }
        }
    }
}

impl SshSession {
    pub fn new(t: SshTarget) -> Result<Self, String> {
        if t.username.trim().is_empty() {
            return Err("Enter the user name of the SSH connection.".into());
        }
        if t.password.is_empty() && t.private_key.trim().is_empty() {
            return Err("Enter a password or a private key for the SSH connection.".into());
        }
        let status = Arc::new(Mutex::new(VncStatus::Connecting { message: format!("Connecting to {}:{} (SSH)...", t.host, t.port) }));
        let parser = Arc::new(Mutex::new(vt100::Parser::new(nz(t.rows.max(2)), nz(t.cols.max(10)), SCROLLBACK)));
        let version = Arc::new(AtomicU64::new(1));
        let running = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::unbounded_channel();

        let (st, pa, ve, run) = (status.clone(), parser.clone(), version.clone(), running.clone());
        let target = t.clone();
        thread::Builder::new()
            .name("ssh-session".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(e) => {
                        set(&st, VncStatus::Disconnected { error: Some(format!("SSH runtime: {}", e)) });
                        return;
                    }
                };
                let end = rt.block_on(run_session(target, st.clone(), pa, ve, rx, run));
                set(&st, VncStatus::Disconnected { error: Some(end) });
            })
            .map_err(|e| format!("Cannot start the SSH thread: {}", e))?;

        Ok(Self { status, parser, version, tx, size: Mutex::new((t.cols, t.rows)), running })
    }

    /// A connected session showing `text`, without a server; what is typed comes out of the receiver.
    #[cfg(test)]
    pub(crate) fn fake(text: &str) -> (Self, mpsc::UnboundedReceiver<Input>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut parser = vt100::Parser::new(nz(24), nz(80), SCROLLBACK);
        parser.process(text.as_bytes());
        let s = Self {
            status: Arc::new(Mutex::new(VncStatus::Connected { width: 80, height: 24, name: "SSH".into() })),
            parser: Arc::new(Mutex::new(parser)),
            version: Arc::new(AtomicU64::new(1)),
            tx,
            size: Mutex::new((80, 24)),
            running: Arc::new(AtomicBool::new(true)),
        };
        (s, rx)
    }

    pub fn status(&self) -> VncStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or(VncStatus::Disconnected { error: None })
    }

    pub fn send(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.tx.send(Input::Data(bytes.to_vec()));
        }
    }

    /// New terminal size in characters (the window changed).
    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.clamp(10, 500), rows.clamp(2, 300));
        let mut s = self.size.lock().unwrap_or_else(|p| p.into_inner());
        if *s == (cols, rows) {
            return;
        }
        *s = (cols, rows);
        if let Ok(mut p) = self.parser.lock() {
            p.set_size(nz(rows), nz(cols));
        }
        self.version.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Input::Resize(cols, rows));
    }

    pub fn disconnect(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl Drop for SshSession {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn nz(v: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(v.max(1)).unwrap_or(std::num::NonZeroU16::MIN)
}

fn set(status: &Arc<Mutex<VncStatus>>, s: VncStatus) {
    if let Ok(mut g) = status.lock() {
        *g = s;
    }
}

/// Connect, check the host key and log in.
async fn login(t: &SshTarget) -> Result<client::Handle<Handler>, String> {
    let pin_error = Arc::new(Mutex::new(None));
    let handler = Handler { host: t.host.clone(), port: t.port, pin_error: pin_error.clone() };
    let config = Arc::new(client::Config { keepalive_interval: Some(Duration::from_secs(30)), ..Default::default() });

    let connected = tokio::time::timeout(Duration::from_secs(12), client::connect(config, (t.host.clone(), t.port), handler)).await;
    let mut session = match connected {
        Err(_) => return Err(format!("No answer from {}:{} in 12 s: is it reachable from this PC (VPN, routing) and is SSH running?", t.host, t.port)),
        Ok(Err(e)) => {
            if let Some(p) = pin_error.lock().ok().and_then(|g| g.clone()) {
                return Err(p);
            }
            return Err(format!("Cannot connect to {}:{}: {}", t.host, t.port, e));
        }
        Ok(Ok(s)) => s,
    };

    // Authentication: key first, then password (plain, then keyboard-interactive)
    let mut ok = false;
    let mut why = String::new();
    if !t.private_key.trim().is_empty() {
        let pass = Some(t.key_passphrase.as_str()).filter(|p| !p.is_empty());
        match russh::keys::decode_secret_key(t.private_key.trim(), pass) {
            Ok(key) => {
                let hash = session.best_supported_rsa_hash().await.ok().flatten().flatten();
                match session.authenticate_publickey(t.username.clone(), PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await {
                    Ok(r) if r.success() => ok = true,
                    Ok(_) => why = "the server refused the private key".into(),
                    Err(e) => why = format!("key login failed: {}", e),
                }
            }
            Err(e) => why = format!("cannot read the private key (wrong passphrase?): {}", e),
        }
    }
    if !ok && !t.password.is_empty() {
        match session.authenticate_password(t.username.clone(), t.password.clone()).await {
            Ok(r) if r.success() => ok = true,
            _ => {
                // Servers with only keyboard-interactive: answer the prompts with the password
                if let Ok(mut r) = session.authenticate_keyboard_interactive_start(t.username.clone(), None::<String>).await {
                    for _ in 0..3 {
                        match r {
                            client::KeyboardInteractiveAuthResponse::Success => {
                                ok = true;
                                break;
                            }
                            client::KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                                let answers = prompts.iter().map(|_| t.password.clone()).collect();
                                match session.authenticate_keyboard_interactive_respond(answers).await {
                                    Ok(next) => r = next,
                                    Err(_) => break,
                                }
                            }
                            _ => break,
                        }
                    }
                }
                if !ok {
                    why = if why.is_empty() { "user name or password refused".into() } else { format!("{}; password refused too", why) };
                }
            }
        }
    }
    if !ok {
        return Err(format!("Login refused by {}: {}", t.host, why));
    }
    Ok(session)
}

/// Run one command and wait for its exit code (blocking: call it from a thread). `on_output`
/// gets the output as it arrives, `stdin` is sent and closed.
pub fn exec(t: SshTarget, command: String, stdin: Vec<u8>, timeout: Duration, mut on_output: impl FnMut(&[u8])) -> Result<u32, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| format!("SSH runtime: {}", e))?;
    let work = async {
        let session = login(&t).await?;
        let mut channel = session.channel_open_session().await.map_err(|e| format!("Cannot open a session channel: {}", e))?;
        channel.exec(true, command).await.map_err(|e| format!("The server refused the command: {}", e))?;
        if !stdin.is_empty() {
            channel.data(&stdin[..]).await.map_err(|e| format!("Connection lost: {}", e))?;
        }
        let _ = channel.eof().await;
        let mut exit = None;
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => on_output(&data),
                ChannelMsg::ExitStatus { exit_status } => exit = Some(exit_status),
                ChannelMsg::Failure => return Err("The server refused to run the command.".into()),
                _ => {}
            }
        }
        let _ = session.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        exit.ok_or_else(|| "Connection lost before the command ended.".to_string())
    };
    rt.block_on(async { tokio::time::timeout(timeout, work).await.unwrap_or_else(|_| Err(format!("No end after {} minutes: stopped waiting.", timeout.as_secs() / 60))) })
}

/// Connect, log in, open a shell and pump data until the end. Returns why it ended.
async fn run_session(
    t: SshTarget,
    status: Arc<Mutex<VncStatus>>,
    parser: Arc<Mutex<vt100::Parser>>,
    version: Arc<AtomicU64>,
    mut rx: mpsc::UnboundedReceiver<Input>,
    running: Arc<AtomicBool>,
) -> String {
    let session = match login(&t).await {
        Ok(s) => s,
        Err(e) => return e,
    };

    let channel = match session.channel_open_session().await {
        Ok(c) => c,
        Err(e) => return format!("Cannot open a session channel: {}", e),
    };
    let (mut cols, mut rows) = (t.cols, t.rows);
    if let Ok(p) = parser.lock() {
        let (r, c) = p.screen().size();
        (rows, cols) = (r.get(), c.get());
    }
    if let Err(e) = channel.request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[]).await {
        return format!("The server refused a terminal: {}", e);
    }
    if let Err(e) = channel.request_shell(false).await {
        return format!("The server refused a shell: {}", e);
    }
    set(&status, VncStatus::Connected { width: cols as u32, height: rows as u32, name: "SSH".into() });

    let (mut read, write) = channel.split();
    let end = loop {
        if !running.load(Ordering::Relaxed) {
            break "SSH session closed".to_string();
        }
        tokio::select! {
            msg = read.wait() => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if let Ok(mut p) = parser.lock() {
                        p.process(&data);
                    }
                    version.fetch_add(1, Ordering::Relaxed);
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => break format!("The remote shell ended (exit status {})", exit_status),
                Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break "The remote shell ended".to_string(),
                _ => {}
            },
            input = rx.recv() => match input {
                Some(Input::Data(d)) => {
                    if let Err(e) = write.data(&d[..]).await {
                        break format!("Connection lost: {}", e);
                    }
                }
                Some(Input::Resize(c, r)) => {
                    let _ = write.window_change(c as u32, r as u32, 0, 0).await;
                }
                None => break "SSH session closed".to_string(),
            },
            _ = tokio::time::sleep(Duration::from_millis(200)) => {}
        }
    };
    let _ = session.disconnect(russh::Disconnect::ByApplication, "", "en").await;
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(s: &SshSession, secs: u64, f: impl Fn(&VncStatus) -> bool) -> VncStatus {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        loop {
            let st = s.status();
            if f(&st) || std::time::Instant::now() > end {
                return st;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// End-to-end against a real sshd: IHC_SSH_TEST="host:port:user:keyfile:passphrase".
    /// cargo test --release live_ssh_server -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_ssh_server() {
        let spec = std::env::var("IHC_SSH_TEST").expect("IHC_SSH_TEST");
        let v: Vec<&str> = spec.splitn(5, ':').collect();
        let key = std::fs::read_to_string(v[3]).unwrap();
        let kh = std::env::temp_dir().join(format!("ihc_ssh_kh_{}.json", std::process::id()));
        let _ = std::fs::remove_file(&kh);
        crate::net::set_test_known_hosts(Some(kh.clone()));
        let target = |pass: &str| SshTarget { host: v[0].into(), port: v[1].parse().unwrap(), username: v[2].into(), password: String::new(), private_key: key.clone(), key_passphrase: pass.into(), cols: 80, rows: 24 };
        let ended = |s: &VncStatus| matches!(s, VncStatus::Disconnected { .. });

        // 1. unknown host key: asks
        let s = SshSession::new(target(v[4])).unwrap();
        let st = wait_for(&s, 15, ended);
        let VncStatus::Disconnected { error: Some(e) } = &st else { panic!("{:?}", st) };
        let (k, fp) = crate::net::parse_untrusted(e).unwrap_or_else(|| panic!("not a host key stop: {}", e));
        println!("1. host key asked: {} {}", k, fp);
        crate::net::trust_fingerprint(&k, &fp).unwrap();

        // 2. pinned: logs in with the key, runs a command, follows a resize
        let s = SshSession::new(target(v[4])).unwrap();
        let st = wait_for(&s, 15, |s| !matches!(s, VncStatus::Connecting { .. }));
        assert!(matches!(st, VncStatus::Connected { .. }), "{:?}", st);
        s.send(b"echo IHC_$((40+2))_OK\r");
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let mut seen = false;
        while std::time::Instant::now() < end && !seen {
            seen = s.parser.lock().unwrap().screen().contents().contains("IHC_42_OK");
            thread::sleep(Duration::from_millis(100));
        }
        println!("2. command output seen: {}", seen);
        assert!(seen);
        s.resize(100, 30);
        s.send(b"stty size\r");
        thread::sleep(Duration::from_millis(800));
        let contents = s.parser.lock().unwrap().screen().contents();
        println!("3. stty size -> {}", contents.lines().filter(|l| l.trim() == "30 100").count());
        assert!(contents.contains("30 100"));
        s.send(b"exit\r");
        let st = wait_for(&s, 10, ended);
        println!("4. after exit: {:?}", st);

        // 3. wrong passphrase: clear error
        let s = SshSession::new(target("wrong")).unwrap();
        let st = wait_for(&s, 15, ended);
        println!("5. wrong passphrase: {:?}", st);
        let VncStatus::Disconnected { error: Some(e) } = &st else { panic!() };
        assert!(e.contains("Login refused"));

        crate::net::set_test_known_hosts(None);
        let _ = std::fs::remove_file(&kh);
    }
}
