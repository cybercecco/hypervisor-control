//! Secure transport for XenAPI JSON-RPC and the VNC console tunnel.
//!
//! XCP-ng hosts ship with self-signed certificates. The previous code could not
//! validate them (minreq always verifies) and silently fell back to plain HTTP,
//! sending `root` credentials and session ids in clear text.
//!
//! This module keeps every connection on TLS:
//! - when "accept self-signed" is OFF, normal CA + hostname validation applies;
//! - when it is ON, the certificate is accepted but pinned on first use (TOFU,
//!   like SSH `known_hosts`): its SHA-256 fingerprint is stored in
//!   `known_hosts.json` and any later change aborts the connection.
//!
//! Plain HTTP is only used when the user explicitly configures port 80.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

static PIN_LOCK: Mutex<()> = Mutex::new(());

/// TLS policy per host: true = self-signed accepted (pinned), false = full CA validation.
/// Hosts never configured (not a login host, not a known pool member) are strict.
static HOST_POLICY: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());

/// Maximum accepted HTTP response size (protects against memory exhaustion).
const MAX_RESPONSE_BYTES: usize = 256 * 1024 * 1024;

/// Apply the trust policy of a connection profile to its login host.
pub fn set_allow_untrusted(host: &str, allow: bool) {
    let mut m = HOST_POLICY.lock().unwrap_or_else(|p| p.into_inner());
    m.insert(host.to_ascii_lowercase(), allow);
}

/// Pool members inherit the policy of the host the pool was logged in through
/// (unless they are themselves login hosts of another profile).
pub fn inherit_policy(login_host: &str, members: &[String]) {
    let mut m = HOST_POLICY.lock().unwrap_or_else(|p| p.into_inner());
    let Some(allow) = m.get(&login_host.to_ascii_lowercase()).copied() else { return };
    for h in members {
        m.entry(h.to_ascii_lowercase()).or_insert(allow);
    }
}

pub fn host_allows_untrusted(host: &str) -> bool {
    let m = HOST_POLICY.lock().unwrap_or_else(|p| p.into_inner());
    m.get(&host.to_ascii_lowercase()).copied().unwrap_or(false)
}

/// Marker put in the error of a connection to a host whose certificate is not
/// pinned yet: `UNTRUSTED_CERT|host:port|fingerprint|`. The UI shows the
/// fingerprint and asks the user before trusting it.
const UNTRUSTED_MARKER: &str = "UNTRUSTED_CERT|";

/// Extract `(host:port, fingerprint)` from an error produced by an unknown certificate.
pub fn parse_untrusted(msg: &str) -> Option<(String, String)> {
    let i = msg.find(UNTRUSTED_MARKER)?;
    let mut parts = msg[i + UNTRUSTED_MARKER.len()..].splitn(3, '|');
    let key = parts.next()?.to_string();
    let fp = parts.next()?.to_string();
    (!key.is_empty() && !fp.is_empty()).then_some((key, fp))
}

/// The user confirmed this fingerprint for `host:port`: pin it.
pub fn trust_fingerprint(key: &str, fp: &str) -> Result<(), String> {
    let _guard = PIN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut pins = load_pins()?;
    pins.insert(key.to_ascii_lowercase(), fp.to_string());
    save_pins(&pins)
}

/// Normalize a SHA-256 fingerprint to `AA:BB:...` (XAPI may omit colons or use lower case).
pub fn normalize_fingerprint(fp: &str) -> Option<String> {
    let hex: String = fp.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_ascii_uppercase();
    if hex.len() != 64 {
        return None;
    }
    Some(hex.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(":"))
}

/// SHA-256 fingerprint (`AA:BB:...`) of the first certificate in a PEM text.
pub fn fingerprint_from_pem(pem: &str) -> Option<String> {
    use base64::Engine;
    let start = pem.find("-----BEGIN CERTIFICATE-----")? + "-----BEGIN CERTIFICATE-----".len();
    let end = start + pem[start..].find("-----END CERTIFICATE-----")?;
    let b64: String = pem[start..end].chars().filter(|c| !c.is_whitespace()).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some(fingerprint(&der))
}

/// Pin pool members' certificates as reported by the (already trusted) pool
/// master, so consoles on other hosts do not ask again. Existing pins win.
pub fn pin_from_master(entries: &[(String, u16, String)]) -> usize {
    let _guard = PIN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let Ok(mut pins) = load_pins() else { return 0 };
    let mut added = 0;
    for (host, port, fp) in entries {
        let Some(fp) = normalize_fingerprint(fp) else { continue };
        let key = format!("{}:{}", host.to_ascii_lowercase(), port);
        if !pins.contains_key(&key) {
            pins.insert(key, fp);
            added += 1;
        }
    }
    if added > 0 && save_pins(&pins).is_err() {
        return 0;
    }
    added
}

/// URL received in an HTTP redirect from XAPI (it carries a query string with `&`).
pub(crate) fn is_valid_redirect_url(url: &str) -> bool {
    parse_url(url).is_ok() && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Redirect from `from` to `to`: a valid URL, and never from HTTPS down to plain
/// HTTP (the URL carries the session id, the body the VM disks). Err: why not.
pub(crate) fn check_redirect(from: &str, to: &str) -> Result<(), String> {
    if !is_valid_redirect_url(to) {
        return Err(format!("refusing unsafe redirect: {}", to));
    }
    let https = |u: &str| u.get(..8).map(|p| p.eq_ignore_ascii_case("https://")).unwrap_or(false);
    if https(from) && !https(to) {
        return Err("refusing insecure HTTPS->HTTP redirect".into());
    }
    Ok(())
}

fn known_hosts_path() -> PathBuf {
    #[cfg(test)]
    {
        if let Some(p) = TEST_KNOWN_HOSTS.lock().ok().and_then(|g| g.clone()) {
            return p;
        }
    }
    crate::config::AppConfig::config_dir().join("known_hosts.json")
}

#[cfg(test)]
static TEST_KNOWN_HOSTS: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_known_hosts(p: Option<PathBuf>) {
    *TEST_KNOWN_HOSTS.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

/// Pinned fingerprints. A missing file is an empty list; an unreadable or
/// corrupted one is an error (and is kept aside), never silently replaced:
/// losing the pins would make every host "new" and trusted again.
fn load_pins() -> Result<BTreeMap<String, String>, String> {
    let path = known_hosts_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("cannot read {:?}: {}", path, e)),
    };
    serde_json::from_str(&text).map_err(|e| {
        let backup = path.with_extension("json.corrupt");
        let _ = std::fs::copy(&path, &backup);
        format!(
            "{:?} is corrupted ({}); a copy was saved as {:?}. Fix or delete it to reconnect.",
            path, e, backup
        )
    })
}

fn save_pins(pins: &BTreeMap<String, String>) -> Result<(), String> {
    let json = serde_json::to_string_pretty(pins).map_err(|e| e.to_string())?;
    crate::config::write_private_file(&known_hosts_path(), json.as_bytes())
}

fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(":")
}

/// Check (or record on first use) the certificate fingerprint for `host:port`.
pub(crate) fn verify_pin(host: &str, port: u16, der: &[u8]) -> Result<(), String> {
    let _guard = PIN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let key = format!("{}:{}", host.to_ascii_lowercase(), port);
    let fp = fingerprint(der);
    let pins = load_pins()?;
    match pins.get(&key) {
        Some(known) if *known == fp => Ok(()),
        Some(known) => Err(format!(
            "TLS CERTIFICATE CHANGED for {} (possible man-in-the-middle).\n\
             Pinned: {}\nOffered: {}\n\
             If the host certificate was legitimately renewed, remove the entry \"{}\" from {:?}.",
            key, known, fp, key, known_hosts_path()
        )),
        // First connection: ask the user (see parse_untrusted / trust_fingerprint).
        None => Err(format!("{}{}|{}|", UNTRUSTED_MARKER, key, fp)),
    }
}

/// Open a TCP connection with timeouts.
pub fn tcp_connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot resolve {}:{}: {}", host, port, e))?
        .collect();
    let mut last = format!("No address for {}:{}", host, port);
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = format!("Failed to connect to {}: {}", addr, e),
        }
    }
    Err(last)
}

/// Wrap a TCP stream in TLS, applying the trust policy described in the module docs.
pub fn tls_wrap(host: &str, port: u16, tcp: TcpStream) -> Result<native_tls::TlsStream<TcpStream>, String> {
    let allow = host_allows_untrusted(host);
    let connector = native_tls::TlsConnector::builder()
        .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .danger_accept_invalid_certs(allow)
        .danger_accept_invalid_hostnames(allow)
        .build()
        .map_err(|e| format!("TLS builder error: {}", e))?;
    let tls = connector
        .connect(host, tcp)
        .map_err(|e| format!("TLS handshake failed with {}: {}", host, e))?;
    if allow {
        let cert = tls
            .peer_certificate()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Server presented no TLS certificate".to_string())?;
        let der = cert.to_der().map_err(|e| e.to_string())?;
        verify_pin(host, port, &der)?;
    }
    Ok(tls)
}

pub(crate) struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// A connected (TLS or plain) byte stream.
pub trait ReadWrite: Read + Write + Send {}
impl<T: Read + Write + Send> ReadWrite for T {}

/// Open a stream to the host of `url` (TLS when https), with the given I/O timeout.
pub(crate) fn connect_url(url: &str, io_timeout: Duration) -> Result<(Box<dyn ReadWrite>, ParsedUrl), String> {
    let u = parse_url(url)?;
    let tcp = tcp_connect(&u.host, u.port, Duration::from_secs(15))?;
    tcp.set_read_timeout(Some(io_timeout)).ok();
    tcp.set_write_timeout(Some(io_timeout)).ok();
    let stream: Box<dyn ReadWrite> = if u.https {
        Box::new(tls_wrap(&u.host, u.port, tcp)?)
    } else {
        Box::new(tcp)
    };
    Ok((stream, u))
}

/// Status code and headers (lower-case names) of an HTTP response.
pub(crate) struct HttpHead {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl HttpHead {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// Read an HTTP response head byte by byte, leaving the body unread in `stream`.
pub(crate) fn read_http_head(stream: &mut dyn Read) -> Result<HttpHead, String> {
    let mut head = Vec::with_capacity(512);
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut b) {
            Ok(0) => return Err("connection closed before HTTP response".into()),
            Ok(_) => head.push(b[0]),
            Err(e) => return Err(format!("reading HTTP response: {}", e)),
        }
        if head.len() > 64 * 1024 {
            return Err("HTTP response head too large".into());
        }
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| "malformed HTTP status line".to_string())?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Ok(HttpHead { status, headers })
}

pub(crate) fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Unsupported URL scheme: {}", url));
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let default_port = if https { 443 } else { 80 };
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        // Bracketed IPv6 literal: [addr] or [addr]:port
        let (addr, after) = rest.split_once(']').ok_or_else(|| format!("Invalid IPv6 literal in {}", url))?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse::<u16>().map_err(|_| format!("Invalid port in {}", url))?,
            None if after.is_empty() => default_port,
            None => return Err(format!("Invalid authority in {}", url)),
        };
        (addr.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            // A bare IPv6 address without brackets has several ':' and no port
            Some((h, p)) if !h.contains(':') => {
                (h.to_string(), p.parse::<u16>().map_err(|_| format!("Invalid port in {}", url))?)
            }
            _ => (authority.to_string(), default_port),
        }
    };
    if !is_safe_host(&host) {
        return Err(format!("Invalid host in URL: {}", url));
    }
    Ok(ParsedUrl { https, host, port, path })
}

/// Hostname / IPv4 / IPv6 literal check. Rejects anything that could be
/// interpreted as an option, a shell metacharacter or a header injection.
pub fn is_safe_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
}

/// POST a JSON body and return the response body as a string.
pub fn post_json(url: &str, body: &str, timeout_secs: u64) -> Result<String, String> {
    let u = parse_url(url)?;
    let timeout = Duration::from_secs(timeout_secs);
    let tcp = tcp_connect(&u.host, u.port, Duration::from_secs(10))?;
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();

    let host_hdr = if u.host.contains(':') { format!("[{}]", u.host) } else { u.host.clone() };
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: inxpire-xcp-control\r\n\
         Content-Type: application/json\r\nAccept: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        u.path, host_hdr, body.len()
    );

    let raw = if u.https {
        let mut s = tls_wrap(&u.host, u.port, tcp)?;
        exchange(&mut s, req.as_bytes(), body.as_bytes())?
    } else {
        let mut s = tcp;
        exchange(&mut s, req.as_bytes(), body.as_bytes())?
    };
    parse_http_response(&raw)
}

/// GET a URL and return the response body as a string.
pub fn get_text(url: &str, timeout_secs: u64) -> Result<String, String> {
    let u = parse_url(url)?;
    let timeout = Duration::from_secs(timeout_secs);
    let tcp = tcp_connect(&u.host, u.port, Duration::from_secs(10))?;
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();

    let host_hdr = if u.host.contains(':') { format!("[{}]", u.host) } else { u.host.clone() };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: inxpire-xcp-control\r\n\
         Accept: application/json\r\nConnection: close\r\n\r\n",
        u.path, host_hdr
    );
    let raw = if u.https {
        let mut s = tls_wrap(&u.host, u.port, tcp)?;
        exchange(&mut s, req.as_bytes(), b"")?
    } else {
        let mut s = tcp;
        exchange(&mut s, req.as_bytes(), b"")?
    };
    parse_http_response(&raw)
}

fn exchange<S: Read + Write>(s: &mut S, head: &[u8], body: &[u8]) -> Result<Vec<u8>, String> {
    s.write_all(head).map_err(|e| format!("Write error: {}", e))?;
    s.write_all(body).map_err(|e| format!("Write error: {}", e))?;
    s.flush().ok();
    let mut out = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > MAX_RESPONSE_BYTES {
                    return Err("Response too large".into());
                }
            }
            // Some TLS servers close without close_notify: treat as EOF if we have data.
            Err(_) if !out.is_empty() => break,
            Err(e) => return Err(format!("Read error: {}", e)),
        }
    }
    Ok(out)
}

fn parse_http_response(raw: &[u8]) -> Result<String, String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Malformed HTTP response (no header terminator)")?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = &raw[split + 4..];
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or_default();
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| format!("Malformed HTTP status line: {}", status_line))?;

    let mut chunked = false;
    let mut content_len: Option<usize> = None;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if k == "content-length" {
                content_len = v.parse().ok();
            }
        }
    }

    let body = if chunked {
        decode_chunked(body)?
    } else if let Some(n) = content_len {
        body[..n.min(body.len())].to_vec()
    } else {
        body.to_vec()
    };

    if !(200..300).contains(&code) {
        return Err(format!("HTTP {} from server", code));
    }
    String::from_utf8(body).map_err(|e| format!("Invalid UTF-8 in response: {}", e))
}

pub(crate) fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let eol = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or("Malformed chunked encoding")?;
        let size_str = String::from_utf8_lossy(&data[..eol]);
        let size = usize::from_str_radix(size_str.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "Malformed chunk size")?;
        data = &data[eol + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size {
            return Err("Truncated chunked body".into());
        }
        out.extend_from_slice(&data[..size]);
        data = data.get(size + 2..).unwrap_or(&[]);
    }
    Ok(out)
}

/// Only http(s) URLs pointing at a safe host may be handed to the OS opener.
pub fn is_safe_http_url(url: &str) -> bool {
    parse_url(url).is_ok() && !url.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '&' | '|' | '^' | '<' | '>' | ';'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn redirects_never_downgrade_to_http() {
        let from = "https://10.0.0.1/import?session_id=x";
        assert!(check_redirect(from, "https://10.0.0.2/import?session_id=x&sr_id=y").is_ok());
        assert_eq!(check_redirect(from, "http://10.0.0.2/import?session_id=x").unwrap_err(), "refusing insecure HTTPS->HTTP redirect");
        assert!(check_redirect(from, "HTTP://10.0.0.2/x").is_err());
        assert!(check_redirect("http://10.0.0.1/x", "http://10.0.0.2/x").is_ok(), "plain-http pools keep working");
        assert!(check_redirect(from, "https://10.0.0.2/a b").is_err());
    }

    use super::*;

    #[test]
    fn parses_urls() {
        let u = parse_url("https://10.0.0.1:443/jsonrpc").unwrap();
        assert!(u.https && u.host == "10.0.0.1" && u.port == 443 && u.path == "/jsonrpc");
        let u = parse_url("http://host.local/jsonrpc").unwrap();
        assert!(!u.https && u.port == 80);
        assert!(parse_url("file:///etc/passwd").is_err());
        assert!(parse_url("https://a b/x").is_err());
    }

    #[test]
    fn parses_ipv6_urls() {
        let u = parse_url("https://[fe80::1]/jsonrpc").unwrap();
        assert_eq!((u.host.as_str(), u.port), ("fe80::1", 443));
        let u = parse_url("https://[2001:db8::5]:8443/x").unwrap();
        assert_eq!((u.host.as_str(), u.port), ("2001:db8::5", 8443));
        assert!(parse_url("https://[fe80::1/x").is_err());
        assert!(parse_url("https://[fe80::1]x/").is_err());
    }

    #[test]
    fn tofu_requires_confirmation_and_fails_closed() {
        let dir = std::env::temp_dir().join(format!("inxpire_pins_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("known_hosts.json");
        let _ = std::fs::remove_file(&file);
        *TEST_KNOWN_HOSTS.lock().unwrap() = Some(file.clone());

        // Unknown host: not pinned, error carries the fingerprint for the dialog.
        let err = verify_pin("10.9.9.9", 443, b"cert-a").unwrap_err();
        let (key, fp) = parse_untrusted(&err).expect("marker");
        assert_eq!(key, "10.9.9.9:443");
        assert_eq!(fp, fingerprint(b"cert-a"));
        // After the user confirms, the same certificate is accepted, another is refused.
        trust_fingerprint(&key, &fp).unwrap();
        assert!(verify_pin("10.9.9.9", 443, b"cert-a").is_ok());
        assert!(verify_pin("10.9.9.9", 443, b"cert-b").unwrap_err().contains("CHANGED"));
        // Pool members reported by the master get pinned; existing pins win.
        let member_fp = fingerprint(b"cert-m").replace(':', "").to_lowercase();
        assert_eq!(pin_from_master(&[("10.9.9.10".into(), 443, member_fp), ("10.9.9.9".into(), 443, "00".repeat(32))]), 1);
        assert!(verify_pin("10.9.9.10", 443, b"cert-m").is_ok());
        assert!(verify_pin("10.9.9.9", 443, b"cert-a").is_ok());
        // Corrupted file: refuse, keep a copy, do not overwrite.
        std::fs::write(&file, "{not json").unwrap();
        assert!(verify_pin("10.9.9.9", 443, b"cert-a").unwrap_err().contains("corrupted"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{not json");
        assert!(dir.join("known_hosts.json.corrupt").exists());

        *TEST_KNOWN_HOSTS.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_policy_defaults_to_strict() {
        assert!(!host_allows_untrusted("203.0.113.77"));
        set_allow_untrusted("203.0.113.1", true);
        inherit_policy("203.0.113.1", &["203.0.113.2".into()]);
        assert!(host_allows_untrusted("203.0.113.2"));
        set_allow_untrusted("203.0.113.3", false);
        inherit_policy("203.0.113.1", &["203.0.113.3".into()]);
        assert!(!host_allows_untrusted("203.0.113.3"), "explicit strict profile wins");
    }

    #[test]
    fn rejects_unsafe_hosts() {
        assert!(is_safe_host("xcp01.inxpire.local"));
        assert!(is_safe_host("fe80::1"));
        assert!(!is_safe_host("-oProxyCommand=evil"));
        assert!(!is_safe_host("1.2.3.4;rm -rf"));
        assert!(!is_safe_host("a&calc"));
    }

    #[test]
    fn safe_url_filter() {
        assert!(is_safe_http_url("https://10.0.0.1/console?uuid=abc"));
        assert!(!is_safe_http_url("https://10.0.0.1/x&calc.exe"));
        assert!(!is_safe_http_url("javascript:alert(1)"));
    }

    #[test]
    fn decodes_http() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(parse_http_response(raw).unwrap(), "{\"a\":1}");
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokEXTRA";
        assert_eq!(parse_http_response(raw).unwrap(), "ok");
        assert!(parse_http_response(b"HTTP/1.1 500 X\r\n\r\n").is_err());
    }
}

/// Decode a `Transfer-Encoding: chunked` body.
pub(crate) fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, String> {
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
