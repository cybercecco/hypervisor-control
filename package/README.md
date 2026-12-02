# Packaging Guide: inXpire Hypervisor Control

This directory contains the packaging specifications, configuration files, and automation scripts to build native distribution packages for **Debian/Ubuntu (`.deb`)** and **macOS (`.app` / `.dmg`)**.

---

## 1. Debian / Ubuntu (`.deb`) Package

### Package Information
- **Package Name:** `inxpire-xcp-control`
- **Version:** `0.1.0`
- **Architecture:** `amd64`
- **Output File:** `target/debian/inxpire-xcp-control_0.1.0_amd64.deb`
- **Binary Destination:** `/usr/bin/inxpire-xcp-control`
- **Desktop Entry:** `/usr/share/applications/inxpire-xcp-control.desktop`
- **Icon:** `/usr/share/pixmaps/inxpire-xcp-control.png`

### Prerequisites (Debian/Ubuntu)
```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libx11-dev libxcursor-dev libxrandr-dev libxi-dev libvulkan-dev dpkg-dev
```

### Build Instructions
Run the packaging script from the `app` folder:
- On Linux / macOS:
```bash
bash package/debian/build-deb.sh
# or build all:
bash package/build-all.sh
```
- On Windows / PowerShell:
```powershell
powershell -ExecutionPolicy Bypass -File package/build-packages.ps1
```

### Installation
```bash
sudo dpkg -i target/debian/inxpire-xcp-control_0.1.0_amd64.deb
# Or via apt to auto-resolve dependencies:
sudo apt install ./target/debian/inxpire-xcp-control_0.1.0_amd64.deb
```

---

## 2. macOS (`.app` Bundle & `.dmg` Disk Image)

### Package Information
- **Bundle Name:** `inXpire Hypervisor Control.app`
- **Bundle ID:** `com.inxpire.xcp-control`
- **Version:** `0.1.0`
- **Target Architectures:** Universal (`x86_64` Intel + `aarch64` Apple Silicon)
- **Output Bundle:** `target/macos/inXpire Hypervisor Control.app`
- **Output DMG:** `target/macos/inXpire-Hypervisor-Control-0.1.0.dmg`

### Prerequisites (macOS)
- Xcode Command Line Tools (`xcode-select --install`)
- Rust toolchain (`rustup target add x86_64-apple-darwin aarch64-apple-darwin`)

### Build Instructions
Run the macOS packaging script:
- On macOS:
```bash
bash package/macos/build-macos.sh
```
- On Windows / PowerShell:
```powershell
powershell -ExecutionPolicy Bypass -File package/build-packages.ps1 -Target macos
```

### Installation
- Double-click `inXpire-Hypervisor-Control-0.1.0.dmg`
- Drag `inXpire Hypervisor Control.app` into the `Applications` folder shortcut
- Launch directly from Finder, Spotlight, or Launchpad.

---

## 3. Cross-Compilation Summary

| Platform | Format | Build Script | Output Target |
| :--- | :--- | :--- | :--- |
| **Debian / Ubuntu Linux** | `.deb` package | `package/debian/build-deb.sh` | `target/debian/*.deb` |
| **macOS (Intel & M-series)** | `.app` & `.dmg` | `package/macos/build-macos.sh` | `target/macos/*.dmg` |
| **Windows 10/11** | `.exe` portable | `cargo build --release` | `target/release/inxpire-xcp-control.exe` |
