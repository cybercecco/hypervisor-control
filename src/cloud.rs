//! Direct access to Dropbox, Google Drive and OneDrive for the shared configuration file.
//!
//! - Sign-in: OAuth 2.0 authorization code with PKCE in the system browser, redirected to
//!   a one-shot listener on `http://localhost:53682/` (RFC 8252, native apps).
//! - Least privilege: each provider only grants a private app folder, never the whole drive:
//!   Dropbox "App folder" access (`Apps/<app name>/`), Google Drive `drive.file`
//!   (only the files this app created; the file sits in My Drive), OneDrive
//!   `Files.ReadWrite.AppFolder` (`Apps/<app name>/`).
//! - The file stored there is the already encrypted vault (see `sync.rs`): the provider
//!   never sees profiles or credentials.
//! - The refresh token is kept on this PC only, encrypted with the local key.
//!
//! The OAuth client ids are not secrets but belong to whoever registers the app with
//! each provider. They are taken at build time (or at run time, for testing) from:
//! `IHC_DROPBOX_APP_KEY`, `IHC_GOOGLE_CLIENT_ID` + `IHC_GOOGLE_CLIENT_SECRET`
//! (Google "Desktop app" clients need it; it is not confidential), `IHC_MS_CLIENT_ID`.
//! A provider without an id is shown as not available in this build.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const REDIRECT_PORT: u16 = 53682;
pub const REDIRECT_URI: &str = "http://localhost:53682/";
const USER_AGENT: &str = concat!("inXpire-Hypervisor-Control/", env!("CARGO_PKG_VERSION"));
/// Largest vault accepted from a provider
const MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    Dropbox,
    GoogleDrive,
    OneDrive,
}

pub const ALL: [Provider; 3] = [Provider::Dropbox, Provider::GoogleDrive, Provider::OneDrive];

impl Provider {
    pub fn id(self) -> &'static str {
        match self {
            Provider::Dropbox => "dropbox",
            Provider::GoogleDrive => "gdrive",
            Provider::OneDrive => "onedrive",
        }
    }

    pub fn from_id(id: &str) -> Option<Provider> {
        ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::Dropbox => "Dropbox",
            Provider::GoogleDrive => "Google Drive",
            Provider::OneDrive => "OneDrive",
        }
    }

    /// Where the file lives, for display
    pub fn location(self) -> &'static str {
        match self {
            Provider::Dropbox => "Dropbox › Apps › (app folder)",
            Provider::GoogleDrive => "Google Drive › My Drive",
            Provider::OneDrive => "OneDrive › Apps › (app folder)",
        }
    }

    fn client_id(self) -> Option<String> {
        let (var, built) = match self {
            Provider::Dropbox => ("IHC_DROPBOX_APP_KEY", option_env!("IHC_DROPBOX_APP_KEY")),
            Provider::GoogleDrive => ("IHC_GOOGLE_CLIENT_ID", option_env!("IHC_GOOGLE_CLIENT_ID")),
            Provider::OneDrive => ("IHC_MS_CLIENT_ID", option_env!("IHC_MS_CLIENT_ID")),
        };
        std::env::var(var).ok().or(built.map(String::from)).filter(|v| !v.trim().is_empty())
    }

    fn client_secret(self) -> Option<String> {
        match self {
            Provider::GoogleDrive => std::env::var("IHC_GOOGLE_CLIENT_SECRET")
                .ok()
                .or(option_env!("IHC_GOOGLE_CLIENT_SECRET").map(String::from))
                .filter(|v| !v.trim().is_empty()),
            _ => None,
        }
    }

    /// The provider can be used in this build
    pub fn available(self) -> bool {
        self.client_id().is_some() && (self != Provider::GoogleDrive || self.client_secret().is_some())
    }

    fn auth_endpoint(self) -> &'static str {
        match self {
            Provider::Dropbox => "https://www.dropbox.com/oauth2/authorize",
            Provider::GoogleDrive => "https://accounts.google.com/o/oauth2/v2/auth",
            Provider::OneDrive => "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        }
    }

    fn token_endpoint(self) -> &'static str {
        match self {
            Provider::Dropbox => "https://api.dropboxapi.com/oauth2/token",
            Provider::GoogleDrive => "https://oauth2.googleapis.com/token",
            Provider::OneDrive => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Provider::Dropbox => "files.content.read files.content.write account_info.read",
            Provider::GoogleDrive => "https://www.googleapis.com/auth/drive.file openid email",
            Provider::OneDrive => "offline_access Files.ReadWrite.AppFolder User.Read",
        }
    }
}

// ---------------------------------------------------------------- HTTPS

pub(crate) struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    fn json(&self) -> Result<serde_json::Value, String> {
        serde_json::from_slice(&self.body).map_err(|e| format!("unexpected answer: {}", e))
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).chars().take(300).collect()
    }
}

/// A string literal body for a Google Drive query: backslash first, then the quote.
fn drive_quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

fn https(method: &str, url: &str, headers: &[(&str, String)], body: &[u8]) -> Result<Resp, String> {
    if !url.starts_with("https://") {
        return Err("refusing a non-HTTPS URL".into());
    }
    let (mut s, u) = crate::net::connect_url(url, Duration::from_secs(60))?;
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nConnection: close\r\nContent-Length: {}\r\n",
        method,
        u.path,
        u.host,
        USER_AGENT,
        body.len()
    );
    for (k, v) in headers {
        if v.contains('\r') || v.contains('\n') {
            return Err("invalid header value".into());
        }
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    s.write_all(body).map_err(|e| e.to_string())?;
    let head = crate::net::read_http_head(&mut s)?;
    let chunked = head.header("transfer-encoding").map(|t| t.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
    let mut raw = Vec::new();
    s.take(MAX_BODY as u64 + 1).read_to_end(&mut raw).map_err(|e| e.to_string())?;
    if raw.len() > MAX_BODY {
        return Err("answer too large".into());
    }
    let body = if chunked { crate::net::dechunk(&raw)? } else { raw };
    Ok(Resp { status: head.status, headers: head.headers, body })
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", k, pct(v))).collect::<Vec<_>>().join("&")
}

/// Percent-encoding for URLs and forms (RFC 3986 unreserved characters kept).
pub fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn random_token(bytes: usize) -> String {
    use aes_gcm::aead::{AeadCore, OsRng};
    let mut v = Vec::new();
    while v.len() < bytes {
        v.extend_from_slice(&aes_gcm::Aes256Gcm::generate_nonce(&mut OsRng));
    }
    v.truncate(bytes);
    B64URL.encode(v)
}

// ---------------------------------------------------------------- sign-in

/// Result of a sign-in.
#[derive(Debug, Clone)]
pub struct SignIn {
    pub provider: Provider,
    pub refresh_token: String,
    /// E-mail or account name, for display
    pub account: String,
}

/// Open the browser on the provider's consent page and wait (up to 5 minutes) for the
/// redirect with the authorization code. Blocking: run it in a thread.
pub fn sign_in(provider: Provider) -> Result<SignIn, String> {
    let client_id = provider.client_id().ok_or("This provider is not available in this build.")?;
    let listener = std::net::TcpListener::bind(("127.0.0.1", REDIRECT_PORT))
        .map_err(|e| format!("Cannot listen on localhost:{} for the sign-in answer: {}", REDIRECT_PORT, e))?;
    let verifier = random_token(48);
    let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_token(18);

    let mut params: Vec<(&str, String)> = vec![
        ("client_id", client_id.clone()),
        ("response_type", "code".into()),
        ("redirect_uri", REDIRECT_URI.into()),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256".into()),
        ("state", state.clone()),
        ("scope", provider.scope().into()),
    ];
    match provider {
        Provider::Dropbox => params.push(("token_access_type", "offline".into())),
        Provider::GoogleDrive => {
            params.push(("access_type", "offline".into()));
            params.push(("prompt", "consent".into()));
        }
        Provider::OneDrive => {
            params.push(("response_mode", "query".into()));
            params.push(("prompt", "select_account".into()));
        }
    }
    let url = format!(
        "{}?{}",
        provider.auth_endpoint(),
        params.iter().map(|(k, v)| format!("{}={}", k, pct(v))).collect::<Vec<_>>().join("&")
    );
    crate::launch::open_sign_in_url(&url).map_err(|e| format!("Cannot open the browser: {}", e))?;

    let code = wait_for_code(&listener, &state, Duration::from_secs(300))?;

    let secret = provider.client_secret();
    let mut fields: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("client_id", &client_id),
        ("redirect_uri", REDIRECT_URI),
        ("code_verifier", &verifier),
    ];
    if let Some(s) = secret.as_deref() {
        fields.push(("client_secret", s));
    }
    let tok = token_request(provider, &fields)?;
    let refresh = tok.refresh.clone().ok_or("The provider did not grant offline access (no refresh token).")?;
    remember_access(provider, &refresh, &tok);
    let account = account_name(provider, &tok.access).unwrap_or_default();
    Ok(SignIn { provider, refresh_token: refresh, account })
}

/// Accept the browser redirect and return the authorization code.
fn wait_for_code(listener: &std::net::TcpListener, state: &str, timeout: Duration) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        if start.elapsed() > timeout {
            return Err("Sign-in timed out (5 minutes).".into());
        }
        let (mut conn, _) = match listener.accept() {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        conn.set_nonblocking(false).ok();
        conn.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let mut buf = vec![0u8; 8192];
        let n = conn.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("").to_string();
        let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
        let params: HashMap<String, String> = query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.to_string(), unpct(v)))
            .collect();
        if params.is_empty() {
            // favicon or a stray request: keep waiting
            let _ = conn.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        let (ok, msg) = if params.get("state").map(|s| s.as_str()) != Some(state) {
            (false, "Invalid sign-in answer (state mismatch).".to_string())
        } else if let Some(err) = params.get("error") {
            (false, format!("Sign-in refused: {} {}", err, params.get("error_description").cloned().unwrap_or_default()))
        } else if params.get("code").map(|c| !c.is_empty()).unwrap_or(false) {
            (true, String::new())
        } else {
            (false, "Sign-in answer without a code.".into())
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>inXpire Hypervisor Control</title>\
             <body style=\"font-family:sans-serif;margin:3em\"><h2>{}</h2><p>{}</p></body>",
            if ok { "Signed in" } else { "Sign-in failed" },
            if ok { "You can close this tab and go back to inXpire Hypervisor Control.".to_string() } else { html_escape(&msg) }
        );
        let _ = conn.write_all(
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", page.len(), page)
                .as_bytes(),
        );
        return if ok { Ok(params["code"].clone()) } else { Err(msg) };
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unpct(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

struct Tokens {
    access: String,
    refresh: Option<String>,
    expires: Instant,
}

fn token_request(provider: Provider, fields: &[(&str, &str)]) -> Result<Tokens, String> {
    let r = https(
        "POST",
        provider.token_endpoint(),
        &[("Content-Type", "application/x-www-form-urlencoded".into())],
        form(fields).as_bytes(),
    )?;
    if r.status != 200 {
        let v = r.json().unwrap_or_default();
        let e = v["error_description"].as_str().or(v["error"].as_str()).map(String::from).unwrap_or_else(|| r.text());
        return Err(format!("{} sign-in error (HTTP {}): {}", provider.name(), r.status, e));
    }
    let v = r.json()?;
    let access = v["access_token"].as_str().ok_or("no access token in the answer")?.to_string();
    let secs = v["expires_in"].as_u64().unwrap_or(3600);
    Ok(Tokens {
        access,
        refresh: v["refresh_token"].as_str().map(String::from),
        expires: Instant::now() + Duration::from_secs(secs.saturating_sub(60)),
    })
}

fn account_name(provider: Provider, access: &str) -> Result<String, String> {
    let auth = ("Authorization", format!("Bearer {}", access));
    let v = match provider {
        Provider::Dropbox => {
            let r = https("POST", "https://api.dropboxapi.com/2/users/get_current_account", &[auth], b"")?;
            r.json()?["email"].as_str().unwrap_or_default().to_string()
        }
        Provider::GoogleDrive => {
            let r = https("GET", "https://openidconnect.googleapis.com/v1/userinfo", &[auth], b"")?;
            r.json()?["email"].as_str().unwrap_or_default().to_string()
        }
        Provider::OneDrive => {
            let r = https("GET", "https://graph.microsoft.com/v1.0/me", &[auth], b"")?;
            let j = r.json()?;
            j["mail"].as_str().or(j["userPrincipalName"].as_str()).unwrap_or_default().to_string()
        }
    };
    Ok(v)
}

// ---------------------------------------------------------------- access tokens

/// Access tokens of this session, and refresh tokens rotated by the provider
/// (OneDrive may return a new one at every refresh) that still have to be saved.
struct Cache {
    access: HashMap<(Provider, String), (String, Instant)>,
    rotated: HashMap<String, String>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<R>(f: impl FnOnce(&mut Cache) -> R) -> R {
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let c = g.get_or_insert_with(|| Cache { access: HashMap::new(), rotated: HashMap::new() });
    f(c)
}

fn remember_access(provider: Provider, refresh: &str, tok: &Tokens) {
    with_cache(|c| {
        c.access.insert((provider, refresh.to_string()), (tok.access.clone(), tok.expires));
    });
}

/// A refresh token replaced by the provider since `old` was saved, if any.
pub fn take_rotated(old: &str) -> Option<String> {
    with_cache(|c| c.rotated.remove(old))
}

fn access_token(provider: Provider, refresh: &str) -> Result<String, String> {
    if let Some(a) = with_cache(|c| c.access.get(&(provider, refresh.to_string())).filter(|(_, exp)| *exp > Instant::now()).map(|(a, _)| a.clone())) {
        return Ok(a);
    }
    let client_id = provider.client_id().ok_or("This provider is not available in this build.")?;
    let secret = provider.client_secret();
    let mut fields: Vec<(&str, &str)> = vec![("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &client_id)];
    if provider == Provider::OneDrive {
        fields.push(("scope", provider.scope()));
    }
    if let Some(s) = secret.as_deref() {
        fields.push(("client_secret", s));
    }
    let tok = token_request(provider, &fields).map_err(|e| format!("{} — sign in again from File › Shared Configuration.", e))?;
    remember_access(provider, refresh, &tok);
    if let Some(new) = tok.refresh.as_ref().filter(|n| n.as_str() != refresh) {
        with_cache(|c| {
            c.rotated.insert(refresh.to_string(), new.clone());
            c.access.insert((provider, new.clone()), (tok.access.clone(), tok.expires));
        });
    }
    Ok(tok.access)
}

// ---------------------------------------------------------------- file operations

/// The vault file in a provider's app folder.
pub struct CloudFile {
    pub provider: Provider,
    pub refresh_token: String,
    pub name: String,
}

impl CloudFile {
    fn auth(&self) -> Result<(&'static str, String), String> {
        Ok(("Authorization", format!("Bearer {}", access_token(self.provider, &self.refresh_token)?)))
    }

    fn fail(&self, what: &str, r: &Resp) -> String {
        format!("{} {} failed (HTTP {}): {}", self.provider.name(), what, r.status, r.text())
    }

    /// Version tag of the file (changes at every write), None if it does not exist.
    pub fn version(&self) -> Result<Option<String>, String> {
        Ok(self.meta()?.map(|(_, v)| v))
    }

    /// (provider file id, version)
    fn meta(&self) -> Result<Option<(String, String)>, String> {
        let auth = self.auth()?;
        match self.provider {
            Provider::Dropbox => {
                let body = serde_json::json!({ "path": format!("/{}", self.name) }).to_string();
                let r = https(
                    "POST",
                    "https://api.dropboxapi.com/2/files/get_metadata",
                    &[auth, ("Content-Type", "application/json".into())],
                    body.as_bytes(),
                )?;
                if r.status == 409 {
                    return Ok(None);
                }
                if r.status != 200 {
                    return Err(self.fail("metadata", &r));
                }
                let v = r.json()?;
                Ok(Some((v["id"].as_str().unwrap_or_default().into(), v["rev"].as_str().unwrap_or_default().into())))
            }
            Provider::GoogleDrive => {
                let q = format!("name = '{}' and trashed = false", drive_quote(&self.name));
                let url = format!(
                    "https://www.googleapis.com/drive/v3/files?spaces=drive&q={}&fields={}&orderBy=modifiedTime%20desc",
                    pct(&q),
                    pct("files(id,version,modifiedTime)")
                );
                let r = https("GET", &url, &[auth], b"")?;
                if r.status != 200 {
                    return Err(self.fail("listing", &r));
                }
                let v = r.json()?;
                Ok(v["files"].as_array().and_then(|a| a.first()).map(|f| {
                    (
                        f["id"].as_str().unwrap_or_default().to_string(),
                        format!("{}", f["version"].as_str().map(String::from).unwrap_or_else(|| f["version"].to_string())),
                    )
                }))
            }
            Provider::OneDrive => {
                let url = format!("https://graph.microsoft.com/v1.0/me/drive/special/approot:/{}", pct(&self.name));
                let r = https("GET", &url, &[auth], b"")?;
                if r.status == 404 {
                    return Ok(None);
                }
                if r.status != 200 {
                    return Err(self.fail("metadata", &r));
                }
                let v = r.json()?;
                Ok(Some((v["id"].as_str().unwrap_or_default().into(), v["eTag"].as_str().unwrap_or_default().into())))
            }
        }
    }

    /// Content and version of the file, None if it does not exist.
    pub fn download(&self) -> Result<Option<(Vec<u8>, String)>, String> {
        let auth = self.auth()?;
        match self.provider {
            Provider::Dropbox => {
                let arg = serde_json::json!({ "path": format!("/{}", self.name) }).to_string();
                let r = https("POST", "https://content.dropboxapi.com/2/files/download", &[auth, ("Dropbox-API-Arg", arg)], b"")?;
                if r.status == 409 {
                    return Ok(None);
                }
                if r.status != 200 {
                    return Err(self.fail("download", &r));
                }
                let rev = r
                    .header("dropbox-api-result")
                    .and_then(|h| serde_json::from_str::<serde_json::Value>(h).ok())
                    .and_then(|v| v["rev"].as_str().map(String::from))
                    .unwrap_or_default();
                Ok(Some((r.body, rev)))
            }
            Provider::GoogleDrive => {
                let Some((id, version)) = self.meta()? else { return Ok(None) };
                let url = format!("https://www.googleapis.com/drive/v3/files/{}?alt=media", pct(&id));
                let r = https("GET", &url, &[self.auth()?], b"")?;
                if r.status != 200 {
                    return Err(self.fail("download", &r));
                }
                Ok(Some((r.body, version)))
            }
            Provider::OneDrive => {
                let Some((_, etag)) = self.meta()? else { return Ok(None) };
                let url = format!("https://graph.microsoft.com/v1.0/me/drive/special/approot:/{}:/content", pct(&self.name));
                let mut r = https("GET", &url, &[auth], b"")?;
                // Graph answers with a redirect to a pre-authenticated download URL:
                // follow it without our token.
                for _ in 0..3 {
                    if !(300..400).contains(&r.status) {
                        break;
                    }
                    let loc = r.header("location").ok_or("redirect without a location")?.to_string();
                    r = https("GET", &loc, &[], b"")?;
                }
                if r.status == 404 {
                    return Ok(None);
                }
                if r.status != 200 {
                    return Err(self.fail("download", &r));
                }
                Ok(Some((r.body, etag)))
            }
        }
    }

    /// Create or replace the file; returns the new version.
    pub fn upload(&self, data: &[u8]) -> Result<String, String> {
        let auth = self.auth()?;
        match self.provider {
            Provider::Dropbox => {
                let arg = serde_json::json!({ "path": format!("/{}", self.name), "mode": "overwrite", "mute": true }).to_string();
                let r = https(
                    "POST",
                    "https://content.dropboxapi.com/2/files/upload",
                    &[auth, ("Dropbox-API-Arg", arg), ("Content-Type", "application/octet-stream".into())],
                    data,
                )?;
                if r.status != 200 {
                    return Err(self.fail("upload", &r));
                }
                Ok(r.json()?["rev"].as_str().unwrap_or_default().to_string())
            }
            Provider::GoogleDrive => {
                let r = match self.meta()? {
                    Some((id, _)) => https(
                        "PATCH",
                        &format!("https://www.googleapis.com/upload/drive/v3/files/{}?uploadType=media&fields=version", pct(&id)),
                        &[auth, ("Content-Type", "application/octet-stream".into())],
                        data,
                    )?,
                    None => {
                        let boundary = format!("ihc{}", random_token(12).replace(['-', '_'], "x"));
                        let meta = serde_json::json!({ "name": self.name, "description": "inXpire Hypervisor Control shared configuration (encrypted)" }).to_string();
                        let mut body = format!(
                            "--{b}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{m}\r\n--{b}\r\nContent-Type: application/octet-stream\r\n\r\n",
                            b = boundary,
                            m = meta
                        )
                        .into_bytes();
                        body.extend_from_slice(data);
                        body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
                        https(
                            "POST",
                            "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart&fields=version",
                            &[auth, ("Content-Type", format!("multipart/related; boundary={}", boundary))],
                            &body,
                        )?
                    }
                };
                if r.status != 200 {
                    return Err(self.fail("upload", &r));
                }
                let v = r.json()?;
                Ok(v["version"].as_str().map(String::from).unwrap_or_else(|| v["version"].to_string()))
            }
            Provider::OneDrive => {
                let url = format!("https://graph.microsoft.com/v1.0/me/drive/special/approot:/{}:/content", pct(&self.name));
                let r = https("PUT", &url, &[auth, ("Content-Type", "application/octet-stream".into())], data)?;
                if r.status != 200 && r.status != 201 {
                    return Err(self.fail("upload", &r));
                }
                Ok(r.json()?["eTag"].as_str().unwrap_or_default().to_string())
            }
        }
    }
}

// ---------------------------------------------------------------- WebDAV

/// The vault file on a WebDAV server (Nextcloud, ownCloud, Synology, QNAP, pCloud, Koofr,
/// Box...), with user name and (app) password. HTTPS only.
pub struct WebDavFile {
    /// Full https URL of the file
    pub url: String,
    pub user: String,
    pub password: String,
}

/// File URL from what the user typed: a folder URL (ending with '/') gets the default name.
pub fn webdav_file_url(typed: &str, file_name: &str) -> Result<String, String> {
    let t = typed.trim();
    if !t.starts_with("https://") {
        return Err("The WebDAV address must start with https://".into());
    }
    crate::net::parse_url(t)?;
    if t.contains(['\r', '\n', ' ']) {
        return Err("Invalid WebDAV address.".into());
    }
    Ok(if t.ends_with('/') { format!("{}{}", t, pct(file_name)) } else { t.to_string() })
}

impl WebDavFile {
    fn auth(&self) -> (&'static str, String) {
        use base64::engine::general_purpose::STANDARD;
        ("Authorization", format!("Basic {}", STANDARD.encode(format!("{}:{}", self.user, self.password))))
    }

    fn fail(&self, what: &str, r: &Resp) -> String {
        match r.status {
            401 | 403 => "WebDAV: user name or password refused.".into(),
            _ => format!("WebDAV {} failed (HTTP {}): {}", what, r.status, r.text()),
        }
    }

    fn tag(r: &Resp) -> String {
        r.header("etag").or(r.header("last-modified")).unwrap_or_default().to_string()
    }

    /// The folder holding the file exists and the credentials are accepted.
    pub fn check_folder(&self) -> Result<(), String> {
        let folder = match self.url.rfind('/') {
            Some(i) if i > "https://".len() => &self.url[..=i],
            _ => return Err("Invalid WebDAV address.".into()),
        };
        let r = https("PROPFIND", folder, &[self.auth(), ("Depth", "0".into()), ("Content-Type", "application/xml".into())], b"")?;
        match r.status {
            200 | 207 => Ok(()),
            404 => Err(format!("WebDAV: the folder {} does not exist.", folder)),
            _ => Err(self.fail("folder check", &r)),
        }
    }

    pub fn version(&self) -> Result<Option<String>, String> {
        let r = https("HEAD", &self.url, &[self.auth()], b"")?;
        match r.status {
            200 => Ok(Some(Self::tag(&r))),
            404 => Ok(None),
            _ => Err(self.fail("check", &r)),
        }
    }

    pub fn download(&self) -> Result<Option<(Vec<u8>, String)>, String> {
        let r = https("GET", &self.url, &[self.auth()], b"")?;
        match r.status {
            200 => {
                let v = Self::tag(&r);
                Ok(Some((r.body, v)))
            }
            404 => Ok(None),
            _ => Err(self.fail("download", &r)),
        }
    }

    pub fn upload(&self, data: &[u8]) -> Result<String, String> {
        let r = https("PUT", &self.url, &[self.auth(), ("Content-Type", "application/octet-stream".into())], data)?;
        if !(200..300).contains(&r.status) {
            return Err(self.fail("upload", &r));
        }
        // Not every server returns the ETag on PUT: ask for it.
        let tag = Self::tag(&r);
        if tag.is_empty() {
            Ok(self.version()?.unwrap_or_default())
        } else {
            Ok(tag)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn drive_query_escapes_backslash_then_quote() {
        assert_eq!(super::drive_quote("a'b"), "a\\'b");
        assert_eq!(super::drive_quote("dir\\"), "dir\\\\");
        // a trailing backslash can no longer eat the closing quote
        assert_eq!(format!("'{}'", super::drive_quote("x\\")), "'x\\\\'");
        assert_eq!(super::drive_quote("o\\'k"), "o\\\\\\'k");
    }

    use super::*;

    #[test]
    fn test_encoding_helpers() {
        assert_eq!(pct("a b/c?d=é"), "a%20b%2Fc%3Fd%3D%C3%A9");
        assert_eq!(unpct("a%20b+c%2F%C3%A9"), "a b c/é");
        assert_eq!(unpct("bad%zz%"), "bad%zz%");
        assert_eq!(form(&[("k", "v w"), ("x", "&")]), "k=v%20w&x=%26");
        let t = random_token(48);
        assert_eq!(t.len(), 64);
        assert_ne!(t, random_token(48));
        for p in ALL {
            assert_eq!(Provider::from_id(p.id()), Some(p));
        }
        assert_eq!(webdav_file_url(" https://nas.lan/dav/it/ ", "f.vault").unwrap(), "https://nas.lan/dav/it/f.vault");
        assert_eq!(webdav_file_url("https://nas.lan/dav/x.vault", "f.vault").unwrap(), "https://nas.lan/dav/x.vault");
        assert!(webdav_file_url("http://nas.lan/dav/", "f").is_err());
    }

    #[test]
    fn test_redirect_listener() {
        // Not the real port: the listener logic only.
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /?code=abc%2F1&state=xyz HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        });
        assert_eq!(wait_for_code(&l, "xyz", Duration::from_secs(5)).unwrap(), "abc/1");
        assert!(h.join().unwrap().contains("Signed in"));

        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /?code=abc&state=forged HTTP/1.1\r\n\r\n").unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
        });
        assert!(wait_for_code(&l, "xyz", Duration::from_secs(5)).unwrap_err().contains("state"));
        h.join().unwrap();
    }
}
