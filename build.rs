// Embeds the inXpire icon and file metadata into the Windows executable.
// Checks the *target* OS, so it also runs when cross-compiling from Linux
// (requires `x86_64-w64-mingw32-windres` from the mingw-w64 package).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    oauth_clients();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("ProductName", "inXpire Hypervisor Control")
        .set("FileDescription", "inXpire Hypervisor Control - XCP-ng and Proxmox VE management console")
        .set("CompanyName", "inXpire S.r.l.")
        .set("LegalCopyright", "inXpire S.r.l.");
    if let Err(e) = res.compile() {
        println!("cargo:warning=Windows resource embedding failed: {}", e);
    }
}

/// OAuth client ids for Dropbox / Google Drive / OneDrive (see src/cloud.rs), read from
/// `oauth-clients.env` (KEY=VALUE lines, not committed) or from the environment.
fn oauth_clients() {
    const KEYS: [&str; 4] = ["IHC_DROPBOX_APP_KEY", "IHC_GOOGLE_CLIENT_ID", "IHC_GOOGLE_CLIENT_SECRET", "IHC_MS_CLIENT_ID"];
    println!("cargo:rerun-if-changed=oauth-clients.env");
    for k in KEYS {
        println!("cargo:rerun-if-env-changed={}", k);
    }
    let file = std::fs::read_to_string("oauth-clients.env").unwrap_or_default();
    for k in KEYS {
        let from_file = file
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .find(|(key, _)| key.trim() == k)
            .map(|(_, v)| v.trim().trim_matches('"').to_string());
        if let Some(v) = std::env::var(k).ok().or(from_file).filter(|v| !v.is_empty()) {
            if v.chars().all(|c| c.is_ascii_graphic()) {
                println!("cargo:rustc-env={}={}", k, v);
            }
        }
    }
}
