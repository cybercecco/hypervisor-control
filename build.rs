// Embeds the inXpire icon and file metadata into the Windows executable.
// Checks the *target* OS, so it also runs when cross-compiling from Linux
// (requires `x86_64-w64-mingw32-windres` from the mingw-w64 package).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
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
