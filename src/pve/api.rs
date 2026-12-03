//! Proxmox VE REST API client (`https://host:8006/api2/json`).
//!
//! TLS goes through `net::connect_url`: same CA / pinning policy and
//! first-connection fingerprint confirmation as the XCP-ng pools.
//!
//! Authentication (pve-access-control):
//! - API token: `username` = `user@realm!tokenid`, `password` = token secret,
//!   sent as `Authorization: PVEAPIToken=user@realm!tokenid=secret`.
//! - Password: `POST /access/ticket` gives a ticket (cookie `PVEAuthCookie`)
//!   and a `CSRFPreventionToken` header for writes. With TOTP enabled the first
//!   answer has `NeedTFA`, and a second `POST /access/ticket` with
//!   `tfa-challenge` and `password=totp:<code>` completes it (PVE 7.2+).

use serde_json::Value;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Tickets last 2 hours on the server: renew well before.
const TICKET_RENEW: Duration = Duration::from_secs(60 * 60);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
enum Auth {
    Token(String),
    Ticket { user: String, ticket: String, csrf: String, issued: Instant },
}

#[derive(Clone)]
pub struct Api {
    /// `https://host:port/api2/json`
    base: String,
    auth: Arc<Mutex<Auth>>,
}

/// Percent-encoding for query strings and form bodies (RFC 3986 unreserved kept).
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn form(params: &[(&str, &str)]) -> String {
    params.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// One HTTP request; returns (status, reason phrase, body).
fn http(method: &str, url: &str, headers: &[(String, String)], body: Option<&str>) -> Result<(u16, String, String), String> {
    http_t(method, url, headers, body, IO_TIMEOUT)
}

/// Response head: status, reason, Content-Length, chunked.
struct Head {
    status: u16,
    reason: String,
    content_len: Option<u64>,
    chunked: bool,
}

/// Send a request and read the response head; the body is left in the stream.
fn send(method: &str, url: &str, headers: &[(String, String)], body: Option<&str>, timeout: Duration) -> Result<(Box<dyn crate::net::ReadWrite>, Head), String> {
    let body = body.unwrap_or("");
    let ctype = (method != "GET").then_some("application/x-www-form-urlencoded");
    send_with(method, url, headers, ctype, body.len() as u64, timeout, &mut |w| w.write_all(body.as_bytes()))
}

/// Like `send`, with the body written by `write_body` (`len` bytes, `ctype`).
fn send_with(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    ctype: Option<&str>,
    len: u64,
    timeout: Duration,
    write_body: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>,
) -> Result<(Box<dyn crate::net::ReadWrite>, Head), String> {
    let (mut stream, u) = crate::net::connect_url(url, timeout)?;
    let host_hdr = if u.host.contains(':') { format!("[{}]:{}", u.host, u.port) } else { format!("{}:{}", u.host, u.port) };
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: inxpire-xcp-control\r\nAccept: application/json\r\nConnection: close\r\n",
        method, u.path, host_hdr
    );
    for (k, v) in headers {
        if v.contains(['\r', '\n']) {
            return Err("invalid header value".into());
        }
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if let Some(ct) = ctype {
        req.push_str(&format!("Content-Type: {}\r\nContent-Length: {}\r\n", ct, len));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| format!("write error: {}", e))?;
    write_body(&mut stream).map_err(|e| format!("write error: {}", e))?;
    stream.flush().ok();

    // Head (kept here instead of net::read_http_head: PVE puts its error text in the reason phrase)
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
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.splitn(3, ' ');
    parts.next();
    let status: u16 = parts.next().and_then(|c| c.parse().ok()).ok_or("malformed HTTP status line")?;
    let reason = parts.next().unwrap_or("").trim().to_string();
    let mut content_len: Option<u64> = None;
    let mut chunked = false;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_len = v.trim().parse().ok(),
                "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                _ => {}
            }
        }
    }
    Ok((stream, Head { status, reason, content_len, chunked }))
}

fn http_t(method: &str, url: &str, headers: &[(String, String)], body: Option<&str>, timeout: Duration) -> Result<(u16, String, String), String> {
    let (mut stream, Head { status, reason, content_len, chunked }) = send(method, url, headers, body, timeout)?;
    let content_len = content_len.map(|n| n as usize);
    const MAX: usize = 64 * 1024 * 1024;
    let mut raw = Vec::new();
    match (chunked, content_len) {
        (false, Some(n)) => {
            if n > MAX {
                return Err("response too large".into());
            }
            raw.resize(n, 0);
            stream.read_exact(&mut raw).map_err(|e| format!("reading HTTP body: {}", e))?;
        }
        _ => {
            let mut buf = [0u8; 16384];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if raw.len() > MAX {
                            return Err("response too large".into());
                        }
                    }
                    Err(_) if !raw.is_empty() => break,
                    Err(e) => return Err(format!("reading HTTP body: {}", e)),
                }
            }
            if chunked {
                raw = crate::net::decode_chunked(&raw)?;
            }
        }
    }
    Ok((status, reason, String::from_utf8_lossy(&raw).into_owned()))
}

/// `data` of a PVE answer, or a readable error.
fn unwrap_data(status: u16, reason: &str, body: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(v.get("data").cloned().unwrap_or(Value::Null));
    }
    let mut msg = match status {
        401 => "authentication failed (wrong user, password or token)".to_string(),
        403 => format!("permission denied: {}", reason),
        _ => format!("HTTP {} {}", status, reason),
    };
    if let Some(errs) = v.get("errors").and_then(|e| e.as_object()) {
        let detail: Vec<String> = errs.iter().map(|(k, e)| format!("{}: {}", k, e.as_str().unwrap_or(&e.to_string()).trim())).collect();
        if !detail.is_empty() {
            msg.push_str(&format!(" ({})", detail.join("; ")));
        }
    }
    Err(msg)
}

/// Outcome of a login attempt.
pub enum Login {
    Ok(Api),
    /// The account has TOTP: a code is required.
    NeedOtp,
}

impl Api {
    pub fn base_for(host: &str, port: u16) -> String {
        let h = if host.contains(':') && !host.starts_with('[') { format!("[{}]", host) } else { host.to_string() };
        format!("https://{}:{}/api2/json", h, port)
    }

    /// Log in. `user` with `!` is an API token id (`password` = secret).
    pub fn login(host: &str, port: u16, user: &str, password: &str, otp: &str) -> Result<Login, String> {
        let base = Self::base_for(host, port);
        if user.contains('!') {
            let api = Api { base, auth: Arc::new(Mutex::new(Auth::Token(format!("PVEAPIToken={}={}", user, password)))) };
            api.get("/version")?;
            return Ok(Login::Ok(api));
        }
        let user = if user.contains('@') { user.to_string() } else { format!("{}@pam", user) };
        let (s, r, b) = http("POST", &format!("{}/access/ticket", base), &[], Some(&form(&[("username", &user), ("password", password)])))?;
        let mut data = unwrap_data(s, &r, &b)?;
        if data.get("NeedTFA").and_then(|v| v.as_i64().or_else(|| v.as_bool().map(i64::from))).unwrap_or(0) != 0 {
            let challenge = data.get("ticket").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let code: String = otp.chars().filter(|c| !c.is_whitespace()).collect();
            if code.is_empty() {
                return Ok(Login::NeedOtp);
            }
            let answer = if code.contains(':') { code } else { format!("totp:{}", code) };
            let (s, r, b) = http(
                "POST",
                &format!("{}/access/ticket", base),
                &[],
                Some(&form(&[("username", &user), ("tfa-challenge", &challenge), ("password", &answer)])),
            )?;
            data = unwrap_data(s, &r, &b).map_err(|e| format!("2FA code rejected: {}", e))?;
        }
        let ticket = data.get("ticket").and_then(|t| t.as_str()).ok_or("no ticket in login answer")?.to_string();
        let csrf = data.get("CSRFPreventionToken").and_then(|t| t.as_str()).unwrap_or("").to_string();
        Ok(Login::Ok(Api { base, auth: Arc::new(Mutex::new(Auth::Ticket { user, ticket, csrf, issued: Instant::now() })) }))
    }

    fn headers(&self, write: bool) -> Vec<(String, String)> {
        match &*self.auth.lock().unwrap_or_else(|p| p.into_inner()) {
            Auth::Token(t) => vec![("Authorization".into(), t.clone())],
            Auth::Ticket { ticket, csrf, .. } => {
                let mut h = vec![("Cookie".into(), format!("PVEAuthCookie={}", enc(ticket)))];
                if write {
                    h.push(("CSRFPreventionToken".into(), csrf.clone()));
                }
                h
            }
        }
    }

    /// Renew a password ticket before it expires (no-op for API tokens).
    pub fn keep_alive(&self) -> Result<(), String> {
        let (user, ticket) = match &*self.auth.lock().unwrap_or_else(|p| p.into_inner()) {
            Auth::Ticket { user, ticket, issued, .. } if issued.elapsed() >= TICKET_RENEW => (user.clone(), ticket.clone()),
            _ => return Ok(()),
        };
        let (s, r, b) = http("POST", &format!("{}/access/ticket", self.base), &[], Some(&form(&[("username", &user), ("password", &ticket)])))?;
        let data = unwrap_data(s, &r, &b)?;
        let ticket = data.get("ticket").and_then(|t| t.as_str()).ok_or("no ticket in renewal answer")?.to_string();
        let csrf = data.get("CSRFPreventionToken").and_then(|t| t.as_str()).unwrap_or("").to_string();
        *self.auth.lock().unwrap_or_else(|p| p.into_inner()) = Auth::Ticket { user, ticket, csrf, issued: Instant::now() };
        Ok(())
    }

    /// Authentication headers for a request made outside this client (console websocket).
    pub fn auth_headers(&self) -> Vec<(String, String)> {
        self.headers(false)
    }

    /// `wss://host:port/api2/json<path>`
    pub fn ws_url(&self, path: &str) -> String {
        format!("wss://{}{}", self.base.trim_start_matches("https://"), path)
    }

    /// `https://host:port/api2/json` (for TLS connections made outside this client)
    pub fn base(&self) -> &str {
        &self.base
    }

    /// GET with a longer I/O timeout (file-restore starts a helper VM on the node).
    pub fn get_slow(&self, path: &str, timeout: Duration) -> Result<Value, String> {
        let (s, r, b) = http_t("GET", &format!("{}{}", self.base, path), &self.headers(false), None, timeout)?;
        unwrap_data(s, &r, &b)
    }

    /// GET a binary body into `target` (streamed). Returns the bytes written.
    pub fn download(&self, path: &str, target: &std::path::Path, timeout: Duration) -> Result<u64, String> {
        let (mut stream, head) = send("GET", &format!("{}{}", self.base, path), &self.headers(false), None, timeout)?;
        if !(200..300).contains(&head.status) {
            let mut b = String::new();
            let _ = (&mut stream).take(64 * 1024).read_to_string(&mut b);
            return unwrap_data(head.status, &head.reason, &b).map(|_| 0);
        }
        let part = target.with_extension("part");
        let mut file = std::fs::File::create(&part).map_err(|e| format!("cannot create {:?}: {}", part, e))?;
        let mut reader: Box<dyn Read> = if head.chunked {
            Box::new(crate::xenapi::transfer::ChunkedReader::new(&mut stream))
        } else if let Some(n) = head.content_len {
            Box::new((&mut stream).take(n))
        } else {
            Box::new(&mut stream)
        };
        let n = std::io::copy(&mut reader, &mut file).map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("download interrupted: {}", e)
        })?;
        drop(file);
        std::fs::rename(&part, target).map_err(|e| format!("cannot rename {:?}: {}", part, e))?;
        Ok(n)
    }

    /// Upload a file (`multipart/form-data`, streamed) with extra form fields;
    /// the answer is usually a UPID (the node copies the file into place).
    pub fn upload(&self, path: &str, fields: &[(&str, &str)], file: &std::path::Path, filename: &str) -> Result<Value, String> {
        let size = std::fs::metadata(file).map_err(|e| format!("cannot read {:?}: {}", file, e))?.len();
        let boundary = format!("----inxpire{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        let (head, tail) = multipart_parts(&boundary, fields, filename);
        let len = head.len() as u64 + size + tail.len() as u64;
        let mut f = std::fs::File::open(file).map_err(|e| format!("cannot open {:?}: {}", file, e))?;
        let ctype = format!("multipart/form-data; boundary={}", boundary);
        let (mut stream, h) = send_with("POST", &format!("{}{}", self.base, path), &self.headers(true), Some(&ctype), len, Duration::from_secs(600), &mut |w| {
            w.write_all(head.as_bytes())?;
            let n = std::io::copy(&mut (&mut f).take(size), w)?;
            if n != size {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "file changed during the upload"));
            }
            w.write_all(tail.as_bytes())
        })?;
        let mut b = String::new();
        let _ = (&mut stream).take(1024 * 1024).read_to_string(&mut b);
        if h.chunked {
            b = String::from_utf8_lossy(&crate::net::decode_chunked(b.as_bytes()).unwrap_or_default()).into_owned();
        }
        unwrap_data(h.status, &h.reason, &b)
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        let (s, r, b) = http("GET", &format!("{}{}", self.base, path), &self.headers(false), None)?;
        unwrap_data(s, &r, &b)
    }

    pub fn post(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, String> {
        let (s, r, b) = http("POST", &format!("{}{}", self.base, path), &self.headers(true), Some(&form(params)))?;
        unwrap_data(s, &r, &b)
    }

    pub fn put(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, String> {
        let (s, r, b) = http("PUT", &format!("{}{}", self.base, path), &self.headers(true), Some(&form(params)))?;
        unwrap_data(s, &r, &b)
    }

    pub fn delete(&self, path: &str) -> Result<Value, String> {
        let (s, r, b) = http("DELETE", &format!("{}{}", self.base, path), &self.headers(true), None)?;
        unwrap_data(s, &r, &b)
    }

    /// Wait for a task (UPID) started on `node`; Ok(()) when it ended with "OK".
    pub fn wait_task(&self, node: &str, upid: &str, timeout: Duration) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let st = self.get(&format!("/nodes/{}/tasks/{}/status", enc(node), enc(upid)))?;
            if st.get("status").and_then(|s| s.as_str()) == Some("stopped") {
                let exit = st.get("exitstatus").and_then(|s| s.as_str()).unwrap_or("");
                return if exit == "OK" || exit.starts_with("WARNINGS") { Ok(()) } else { Err(exit.to_string()) };
            }
            if start.elapsed() > timeout {
                return Err("task still running after the timeout (it continues on the server)".into());
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
    }
}

/// Multipart text before and after the file content.
fn multipart_parts(boundary: &str, fields: &[(&str, &str)], filename: &str) -> (String, String) {
    let clean: String = filename.chars().filter(|c| !matches!(c, '"' | '\r' | '\n' | '/' | '\\')).collect();
    let mut head = String::new();
    for (k, v) in fields {
        head.push_str(&format!("--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n", boundary, k, v));
    }
    head.push_str(&format!("--{}\r\nContent-Disposition: form-data; name=\"filename\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n", boundary, clean));
    (head, format!("\r\n--{}--\r\n", boundary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart() {
        let (h, t) = multipart_parts("B", &[("content", "iso")], "a\"b.iso");
        assert!(h.starts_with("--B\r\nContent-Disposition: form-data; name=\"content\"\r\n\r\niso\r\n--B\r\n"));
        assert!(h.contains("filename=\"ab.iso\""));
        assert!(h.ends_with("\r\n\r\n"));
        assert_eq!(t, "\r\n--B--\r\n");
    }

    #[test]
    fn encoding() {
        assert_eq!(enc("root@pam"), "root%40pam");
        assert_eq!(enc("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(form(&[("username", "u@pve"), ("password", "p+w")]), "username=u%40pve&password=p%2Bw");
    }

    #[test]
    fn errors_are_readable() {
        assert!(unwrap_data(401, "authentication failure", "").unwrap_err().contains("authentication failed"));
        let e = unwrap_data(400, "Parameter verification failed.", r#"{"data":null,"errors":{"vmid":"invalid format"}}"#).unwrap_err();
        assert!(e.contains("vmid: invalid format"), "{}", e);
        assert_eq!(unwrap_data(200, "OK", r#"{"data":{"version":"8.2"}}"#).unwrap()["version"], "8.2");
    }

    #[test]
    fn base_url() {
        assert_eq!(Api::base_for("10.0.0.5", 8006), "https://10.0.0.5:8006/api2/json");
        assert_eq!(Api::base_for("fe80::1", 8006), "https://[fe80::1]:8006/api2/json");
    }
}
