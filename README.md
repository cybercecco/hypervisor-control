# Hypervisor Control

**inXpire xcp control** — a native desktop console for **XCP-ng / XenServer** pools and **Proxmox VE** clusters, written in Rust ([egui](https://github.com/emilk/egui)). Linux, Windows and macOS.

[English](#english) · [Italiano](#italiano)

![XCP-ng pool](docs/screenshots/xcp-pool.png)

---

## English

### What it is

A fast, single-binary management console inspired by **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)** (the community continuation of Citrix XenCenter / XenAdmin). It keeps the familiar layout — infrastructure tree on the left, General / Memory / Storage / Networking / Console / Performance / Snapshots / Tasks tabs on the right — and runs natively on all three desktop platforms.

### Features

**XCP-ng / XenServer (XAPI)**
- Several pools connected at the same time; VMs, hosts, SRs, networks, NICs (real link speed / duplex from `PIF_metrics`).
- VNC console for VMs and for the host control domain (dom0), physical-key keyboard (QEMU extended key events), aspect ratio kept.
- Power operations, migration, snapshots, disks, NICs, memory, HA configuration, cross-pool VM copy.
- Performance graphs from the host RRD (`rrd_updates`).
- Tasks with start time and estimated end (computed like Xen Orchestra).
- TLS with certificate pinning and first-connection fingerprint confirmation; pool members' certificates pinned from the master.
- Saved passwords encrypted (AES-256-GCM) with the key in the OS keychain.

**Xen Orchestra integration (one XO per pool)**
- Backup status per VM, restore points, restore as a new VM (optionally with new MAC addresses), file-level restore.
- Backup jobs: create / edit / delete, cron schedules and retention; smart-mode and replication jobs keep their selection.
- Sign-in with password + 2FA code or with an authentication token.

**Proxmox VE**
- Cluster, nodes, QEMU VMs and LXC containers in the same tree; API token or password + TOTP.
- Console (VMs, containers, node shell) over the Proxmox VNC websocket.
- Performance graphs (`rrddata`), real guest IPs (QEMU guest agent / LXC).
- Snapshots, migration between nodes, power operations, new VM / container, memory / vCPU / disks / NICs.
- vzdump backups: run now, restore as a new guest, scheduled jobs with retention, HA resources.
- Proxmox Backup Server storages, including file-level restore.

### Screenshots

| Xen Orchestra backups | Proxmox backups | Proxmox snapshots |
|---|---|---|
| ![XO backups](docs/screenshots/xo-backups.png) | ![Proxmox backups](docs/screenshots/pve-backups.png) | ![Proxmox snapshots](docs/screenshots/pve-snapshots.png) |

Screenshots taken with sample data.

### Download

Ready-made packages are on the **[Releases](../../releases)** page:

| Platform | File | Notes |
|---|---|---|
| Debian / Ubuntu (amd64) | `inxpire-xcp-control_<version>_amd64.deb` | `sudo apt install ./inxpire-xcp-control_<version>_amd64.deb` |
| macOS (Apple Silicon + Intel) | `inXpire-xcp-control-<version>.dmg` | Ad-hoc signed, not notarized: the first time, right-click the app → *Open*. |
| Windows (x64) | `inxpire-xcp-control.exe` | Not code-signed: SmartScreen asks for confirmation (*More info → Run anyway*). Cross-compiled; less tested than Linux and macOS. |

### Build from source

Requirements: Rust (stable). On Linux also `build-essential pkg-config libx11-dev libxcursor-dev libxrandr-dev libxi-dev libvulkan-dev`.

```bash
cargo build --release            # binary in target/release/
bash package/debian/build-deb.sh # .deb (Linux)
bash package/macos/build-macos.sh # universal .app / .dmg (on macOS)
```

Windows from Linux: `cargo build --release --target x86_64-pc-windows-gnu` with the mingw-w64 toolchain. See [package/README.md](package/README.md).

### Status

Tested on real XCP-ng pools with Xen Orchestra and on a Proxmox VE test cluster, but it is young software: cross-pool copy and the HA configuration have not been tried on production pools yet, and every write operation (restores, migrations, HA, job changes) should be tried on non-critical machines first. Issues and pull requests are welcome.

### Credits

- **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)** by the [XCP-ng](https://github.com/xcp-ng) project — the inspiration for this project: its layout, workflows and many behaviours were the reference. Thank you to the XCP-ng team and community.
- **XenAdmin / XenCenter** by Citrix Systems / Cloud Software Group, from which XCP-ng Center derives. Its BSD-2-Clause license is included in [LICENSES/XenAdmin-BSD-2-Clause.txt](LICENSES/XenAdmin-BSD-2-Clause.txt).
- **[Xen Orchestra](https://github.com/vatesfr/xen-orchestra)** by Vates — the backup integration uses its JSON-RPC API.
- **[Proxmox VE](https://www.proxmox.com/)** and Proxmox Backup Server.
- Rust crates listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md); a patched copy of `egui-winit` is in `vendor/` (see `vendor/egui-winit/PATCH.md`).

This project is independent and not affiliated with XCP-ng, Vates, Citrix / Cloud Software Group or Proxmox Server Solutions. All trademarks belong to their owners.

### License

BSD-2-Clause — see [LICENSE](LICENSE). © 2026 inXpire S.r.l.

---

## Italiano

### Cos'è

Una console di gestione veloce, in un unico eseguibile, ispirata a **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)** (la continuazione comunitaria di Citrix XenCenter / XenAdmin). Mantiene l'impostazione nota — albero dell'infrastruttura a sinistra, tab General / Memory / Storage / Networking / Console / Performance / Snapshots / Tasks a destra — e gira in modo nativo su Linux, Windows e macOS.

### Funzioni

**XCP-ng / XenServer (XAPI)**
- Più pool collegati insieme; VM, host, SR, reti, schede di rete (velocità e duplex reali da `PIF_metrics`).
- Console VNC delle VM e della control domain (dom0) degli host, tastiera fisica (QEMU extended key event), proporzioni corrette.
- Accensione / spegnimento, migrazione, snapshot, dischi, schede di rete, memoria, configurazione HA, copia di VM tra pool.
- Grafici di performance dall'RRD dell'host (`rrd_updates`).
- Task con ora di inizio e fine stimata (calcolata come in Xen Orchestra).
- TLS con certificati pinnati e conferma dell'impronta alla prima connessione; certificati dei membri del pool presi dal master.
- Password salvate cifrate (AES-256-GCM) con la chiave nel portachiavi del sistema.

**Integrazione con Xen Orchestra (un XO per pool)**
- Stato dei backup per VM, punti di ripristino, ripristino come nuova VM (anche con MAC nuovi), ripristino di singoli file.
- Job di backup: creazione, modifica, eliminazione, pianificazioni cron e retention; i job smart-mode e di replica mantengono la loro selezione.
- Accesso con password + codice 2FA oppure con token di autenticazione.

**Proxmox VE**
- Cluster, nodi, VM QEMU e container LXC nello stesso albero; token API oppure password + TOTP.
- Console (VM, container, shell del nodo) tramite il websocket VNC di Proxmox.
- Grafici di performance (`rrddata`), IP reali dei guest (QEMU guest agent / LXC).
- Snapshot, migrazione tra nodi, accensione / spegnimento, nuova VM / container, memoria, vCPU, dischi, schede di rete.
- Backup vzdump: backup immediato, ripristino come nuovo guest, job pianificati con retention, risorse HA.
- Storage Proxmox Backup Server, compreso il ripristino di singoli file.

### Download

I pacchetti pronti sono nella pagina **[Releases](../../releases)**:

| Piattaforma | File | Note |
|---|---|---|
| Debian / Ubuntu (amd64) | `inxpire-xcp-control_<versione>_amd64.deb` | `sudo apt install ./inxpire-xcp-control_<versione>_amd64.deb` |
| macOS (Apple Silicon + Intel) | `inXpire-xcp-control-<versione>.dmg` | Firma ad-hoc, non notarizzata: la prima volta clic destro sull'app → *Apri*. |
| Windows (x64) | `inxpire-xcp-control.exe` | Senza firma: SmartScreen chiede conferma (*Ulteriori informazioni → Esegui comunque*). Compilato da Linux, meno collaudato di Linux e macOS. |

### Compilare dai sorgenti

Serve Rust (stable); su Linux anche `build-essential pkg-config libx11-dev libxcursor-dev libxrandr-dev libxi-dev libvulkan-dev`.

```bash
cargo build --release            # eseguibile in target/release/
bash package/debian/build-deb.sh # pacchetto .deb (Linux)
bash package/macos/build-macos.sh # .app / .dmg universale (su macOS)
```

Windows da Linux: `cargo build --release --target x86_64-pc-windows-gnu` con mingw-w64. Dettagli in [package/README.md](package/README.md).

### Stato

Provata su pool XCP-ng reali con Xen Orchestra e su un cluster Proxmox VE di test, ma è un software giovane: la copia tra pool e la configurazione HA non sono ancora state provate su pool di produzione, e ogni operazione di scrittura (ripristini, migrazioni, HA, modifiche ai job) va provata prima su macchine non critiche. Segnalazioni e pull request sono benvenute.

### Ringraziamenti

- **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)** del progetto [XCP-ng](https://github.com/xcp-ng) — la fonte di ispirazione di questo progetto: impostazione, flussi di lavoro e molti comportamenti sono stati il riferimento. Grazie al team e alla comunità di XCP-ng.
- **XenAdmin / XenCenter** di Citrix Systems / Cloud Software Group, da cui XCP-ng Center deriva. La sua licenza BSD-2-Clause è inclusa in [LICENSES/XenAdmin-BSD-2-Clause.txt](LICENSES/XenAdmin-BSD-2-Clause.txt).
- **[Xen Orchestra](https://github.com/vatesfr/xen-orchestra)** di Vates — l'integrazione dei backup usa le sue API JSON-RPC.
- **[Proxmox VE](https://www.proxmox.com/)** e Proxmox Backup Server.
- Le librerie Rust elencate in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md); una copia modificata di `egui-winit` è in `vendor/` (vedi `vendor/egui-winit/PATCH.md`).

Progetto indipendente, non affiliato a XCP-ng, Vates, Citrix / Cloud Software Group o Proxmox Server Solutions. I marchi appartengono ai rispettivi proprietari.

### Licenza

BSD-2-Clause — vedi [LICENSE](LICENSE). © 2026 inXpire S.r.l.
