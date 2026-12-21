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

/// OAuth client ids for Dropbox / Google Drive / OneDrive (see src/cloud.rs). They are
/// never committed: see `oauth-clients.env.example`. Precedence, per key (first non-empty
/// value wins):
///   1. the `IHC_*` environment variable;
///   2. the KEY=VALUE file named by the `IHC_OAUTH_ENV` environment variable;
///   3. `$HOME/.config/ihc/oauth-clients.env` (`%USERPROFILE%\.config\ihc\...` on Windows hosts);
///   4. `./oauth-clients.env` in the crate folder (old checkouts; the Mac build receives it there).
fn oauth_clients() {
    const KEYS: [&str; 4] = ["IHC_DROPBOX_APP_KEY", "IHC_GOOGLE_CLIENT_ID", "IHC_GOOGLE_CLIENT_SECRET", "IHC_MS_CLIENT_ID"];
    println!("cargo:rerun-if-env-changed=IHC_OAUTH_ENV");
    for k in KEYS {
        println!("cargo:rerun-if-env-changed={}", k);
    }
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("IHC_OAUTH_ENV").filter(|p| !p.is_empty()) {
        candidates.push(p.into());
    }
    let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    if let Some(home) = std::env::var_os(home_var).filter(|p| !p.is_empty()) {
        let dir = std::path::Path::new(&home).join(".config").join("ihc");
        // Watch the folder too, so creating the file later triggers a rebuild.
        if dir.is_dir() {
            println!("cargo:rerun-if-changed={}", dir.display());
        }
        candidates.push(dir.join("oauth-clients.env"));
    }
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from).unwrap_or_default();
    candidates.push(manifest.join("oauth-clients.env"));
    // Only existing files are watched: a missing rerun-if-changed path makes cargo rerun
    // the build script on every build.
    let files: Vec<String> = candidates
        .iter()
        .filter(|p| p.is_file())
        .map(|p| {
            println!("cargo:rerun-if-changed={}", p.display());
            std::fs::read_to_string(p).unwrap_or_default()
        })
        .collect();
    let mut google = false;
    for k in KEYS {
        let from_files = files.iter().find_map(|file| {
            file.lines()
                .map(str::trim)
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.split_once('='))
                .find(|(key, _)| key.trim() == k)
                .map(|(_, v)| v.trim().trim_matches('"').to_string())
                .filter(|v| !v.is_empty())
        });
        let value = std::env::var(k).ok().filter(|v| !v.is_empty()).or(from_files);
        if let Some(v) = value {
            if v.chars().all(|c| c.is_ascii_graphic()) {
                println!("cargo:rustc-env={}={}", k, v);
                google |= k == "IHC_GOOGLE_CLIENT_ID";
            }
        }
    }
    if !google {
        println!(
            "cargo:warning=No IHC_GOOGLE_CLIENT_ID found (env, IHC_OAUTH_ENV, ~/.config/ihc/oauth-clients.env, ./oauth-clients.env): cloud sync logins will be disabled in this build"
        );
    }
}
