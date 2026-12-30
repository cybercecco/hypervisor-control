# inXpire Hypervisor Control

![inXpire Hypervisor Control](assets/inxpire-logo.png)

A native desktop console for **XCP-ng / XenServer** pools and **Proxmox VE** clusters, written in Rust ([egui](https://github.com/emilk/egui)). Linux, Windows and macOS.

[English](#english) · [Italiano](#italiano)

![XCP-ng pool](docs/screenshots/xcp-pool.png)

---

## English

**inXpire Hypervisor Control** manages virtualization infrastructure from one fast desktop application, without a web browser and without installing anything on the servers.

- **One console for two platforms.** XCP-ng / XenServer pools and Proxmox VE clusters appear side by side in the same tree, with the same tabs and the same actions.
- **Familiar from day one.** The layout follows **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)**, the community continuation of Citrix XenCenter: infrastructure tree on the left, detail tabs on the right.
- **Backups included.** It reads and drives Xen Orchestra backups for XCP-ng, and vzdump / Proxmox Backup Server for Proxmox VE: status per VM, restores, single files, scheduled jobs and retention.
- **Single binary.** About 20 MB, native on Linux, Windows and macOS.
- **Secure by default.** TLS certificates are pinned at the first connection after you confirm the fingerprint. Saved passwords are encrypted with a key kept in the operating system's keychain.
- **Open source.** BSD-2-Clause license. The app talks only to the public APIs of XAPI, Xen Orchestra and Proxmox VE.

It is made by [inXpire](https://www.inxpire.it) for its daily system-administration work and shared with the community.

### Screenshots

| XCP-ng pool | Networking (NIC speed / duplex) |
|---|---|
| ![XCP-ng pool](docs/screenshots/xcp-pool.png) | ![Networking](docs/screenshots/xcp-networking.png) |
| **Xen Orchestra backups** | **Proxmox VE backups** |
| ![Xen Orchestra backups](docs/screenshots/xo-backups.png) | ![Proxmox VE backups](docs/screenshots/pve-backups.png) |
| **Proxmox VE snapshots** | |
| ![Proxmox VE snapshots](docs/screenshots/pve-snapshots.png) | |

Screenshots taken with sample data (no real infrastructure).

### Feature guide

#### Connecting

- **Add a pool or cluster:** *File → Add Server...*.
  - **XCP-ng / XenServer:** enter the address of the pool master and a XAPI account. Usually `root`.
  - **Proxmox VE:** choose *Proxmox VE*. Use `root@pam` with a password (and the TOTP code if the account has one), or an API token `user@pve!tokenid`.
- **Several pools at once:** each connection stays open while you add more.
- **Saved connections:** *File → Connect to Saved Pool*. Connections marked "auto connect" open when the app starts.
- **First connection:** the app shows the server's certificate fingerprint. Compare it with the server and confirm it. From then on, a different certificate stops the connection.

#### Infrastructure tree

- **Contents:** pools / clusters, then hosts / nodes, then VMs and containers, then storage and networks. Storage and Networks start collapsed.
- **Coloured dots:**
  - next to a pool, the connection state;
  - next to a VM, the power state;
  - the 🛡 shield, the last backup.
- **Right-click** any item for its actions.
- **Click the task in the status bar** to list the running tasks of every connected pool, with their progress. Click a title to sort, here and in the *Tasks* tab; *Hide tasks at 0%* leaves out those that have not advanced (not on Proxmox, which does not tell the progress).
- **Ctrl+F** filters the tree by name.

#### Starting and stopping VMs

- **One VM:** select it, then use the toolbar (*Start*, *Shut Down*, *Reboot*, *Suspend*, *Resume*), the *VM* menu or right-click.
- **Several VMs:**
  - **Ctrl+click** (Cmd on macOS) adds or removes a VM.
  - **Shift+click** selects a range.
  - The toolbar buttons show how many VMs they will act on. Right-click a selected VM for the forced variants as well.
  - A confirmation lists the VMs involved and skips those already in the requested state. The calls run in parallel.

#### Moving and copying VMs (drag and drop)

Drag a VM from the tree and drop it:

| Dropped on | What happens |
|---|---|
| Another host / node of the same pool or cluster | Moves it, after a confirmation. On XCP-ng: live migration if running (shared storage needed), home server if halted. On Proxmox VE: online migration for VMs, restart migration for running containers. |
| Another XCP-ng pool, or one of its hosts | Opens *Copy VM to another pool*. You choose the storage and network; new MAC addresses are optional. |
| A pool / cluster that involves Proxmox VE | Not supported: the target turns red and explains why. |

#### Console

- **Console tab:** opens the VNC console of the selected VM, container, or host control domain (dom0 / node shell).
- **Paste in the console** (button or Ctrl+Shift+V): types the text of the clipboard key by key, so it works at the login too. Choose the keyboard layout set in the VM (US or Italian).
- **Separate windows:** *Undock* opens a console or a Remote session in its own window, to keep several in view; SSH can also open in the system terminal.
- **Remote tags:** the 🏷 button of the Remote tab lists the tags in use, to show only the connections that have those chosen; a click on a `#tag` in the tree does the same, and `#text` in the search looks only at the tags. *Reachable only* hides the machines whose port does not answer. Add or remove tags in the details, in *Edit* or with a right click.
- **Guest agent:** the General tab shows whether the XCP-ng guest tools / QEMU guest agent are running; it compares them with the current version read from the official repositories and marks the VMs whose agent is missing or older. It installs or updates them with the login saved in Remote: over SSH on Linux, over WinRM on Windows (after a snapshot, without restarting the VM).
- **Keyboard:** keys travel as physical keys, so non-US layouts work.
- **Aspect ratio** stays correct when the window is resized.
- **Ctrl+Alt+Del:** *VM → Send Ctrl+Alt+Del*.

#### Performance, tasks and logs

- **Performance tab:** CPU, memory, disk and network graphs from the host RRD (XCP-ng) or `rrddata` (Proxmox VE). The refresh rate can be changed.
- **Tasks tab:** running operations with progress, start time and estimated end.
- **History tab:** everything the app did, with the outcome.

#### Snapshots

- **Snapshots tab:** take, revert and delete snapshots; on Proxmox VE also create a new guest from a snapshot.
- Before reverting, the app can take a safety snapshot of the current state.

#### Backups

- **XCP-ng with Xen Orchestra:** in the *Backups* tab, connect the Xen Orchestra that backs up the pool, with a password + 2FA code or a token. Then you can:
  - see the backup status of each VM and its restore points;
  - restore a VM as a new VM, optionally with new MAC addresses;
  - restore single files;
  - create, edit and delete backup jobs with cron schedules and retention. Smart-mode and replication jobs keep their selection.
- **Proxmox VE:** in the *Backups* tab you can:
  - run a vzdump backup now;
  - restore a backup as a new guest;
  - manage scheduled jobs with retention (`prune-backups`), including "all VMs" jobs;
  - use Proxmox Backup Server storages, including restoring single files.

#### High availability, storage and networking

- **High availability:** *Pool → High Availability...* (XCP-ng) or *Pool → Proxmox HA...*.
- **Storage tab:** repositories, disks and usage. *Storage* menu: new SR, rescan, attach / detach.
- **Networking tab:**
  - networks and physical NICs, with VLAN tags;
  - real link speed and duplex where the NIC reports them;
  - real IP addresses of the guests (guest agent / LXC).

#### XCP-ng / XenServer administration

- **XCP-ng administration** window (*Pool*, *Server* and *VM* menus):
  - *Pool*: alerts (filter by priority, dismiss), networks (VLAN, bond, SR-IOV where supported), access (roles, Active Directory subjects, external authentication), certificates, hardware (PCI / GPU / USB).
  - *Server*: maintenance (checks which VMs block the evacuation, then evacuates and disables the host), updates (check and install with `updater.py`; the host restart stays manual), host log, USB passthrough.
  - *VM*: VM options (vTPM on XCP-ng 8.3 with UEFI VMs, appliance membership), move a disk to another SR, snapshot schedules (VMSS), vApps.
- **VM Properties**: sockets and cores per socket, active vCPUs, CPU weight / cap / mask, firmware, Secure Boot, boot order, auto power-on, start delay, HA priority, home server, protection from deletion / shutdown / migration, NIC type, VGA and video RAM, nested virtualization, Viridian, Windows Update drivers, shadow memory, suspend SR. Only the changed settings are sent.
- *Restart Toolstack* (*Server* menu, or right-click a host) runs `host.restart_agent`; *Add VLAN* creates the network and the VLAN on the chosen NIC.
- Every destructive action asks for confirmation. Rebooting or shutting down a host lists the VMs running on it; on XCP-ng the host enters maintenance mode, the VMs are migrated or shut down (your choice), then it goes down. If a step fails, the host stays on and the reason is shown.

#### Proxmox VE administration

- **Guests** (*VM* menu and right-click in the tree):
  - clone (full or linked from a template, to another node or storage), convert to template, delete with the disks;
  - new guest from a snapshot (*Snapshots* tab);
  - *Proxmox Guest Tools*: start at boot and start order, protection, tags, move a disk to another storage, guest firewall (on / off, rules);
  - hardware: CPU type, sockets / NUMA, SeaBIOS or UEFI (with the EFI disk), i440fx / q35, display, PCI and USB passthrough (host devices or cluster mappings);
  - cloud-init (user, password, SSH keys, IP, DNS, drive, regenerate), QEMU guest agent (OS, file systems, fstrim, freeze / thaw, run a command and read its output);
  - unused disks (destroy), reassign a disk to another guest, migration to another Proxmox cluster.
- **Pool → Proxmox Administration...** (also from the node menu), in three groups:
  - *Node*: updates (list, index refresh, **install** in the node console), services, syslog, certificates and ACME order / renew, physical disks with SMART, ZFS / LVM / LVM-thin (create, wipe, GPT), DNS / time zone / `/etc/hosts` / subscription, network interfaces (bridge, bond, VLAN, apply / revert), start / stop / migrate all, download from a URL;
  - *Storage*: content browser (delete, notes, protection), backup prune (dry run first), upload of ISO / templates from this PC, container template catalogue, storage definitions (directory, NFS, SMB, Proxmox Backup Server);
  - *Cluster*: replication, resource pools, HA groups (and PVE 9 rules), users / groups / permissions / API tokens, SDN zones / VNets / subnets, notification targets and metric servers, PCI / USB mappings, Ceph health and cluster firewall (read-only), cluster log, datacenter options, task list with logs.
  - Every destructive action asks for confirmation; the interfaces carrying the node's management address cannot be deleted.
- Coverage of the Proxmox VE API and what is still missing: [docs/PROXMOX_FEATURE_MAP.md](docs/PROXMOX_FEATURE_MAP.md) (Italian).

#### Appearance

- **Theme menu** (top right, or *View > Theme*): seven colour palettes and the previous look (*Legacy*), each light or dark.
- **Glass:** translucent panels over the inXpire globe, on by default; turn it off in the same menu. The percentage next to it sets how much the globe shows through the panels (0% = opaque, 60% = usual value). Not available in Legacy.
- **Text size:** *A-* and *A+* in the same menu, from 80% to 200%: text and interface grow together, and the resolution of the remote sessions does not change. Also with Ctrl + and Ctrl -, outside the consoles.
- The choice is kept on this PC only: it is not part of the shared configuration.

### Guidelines for safe use

- Try every write operation on non-critical machines first: restores, migrations, HA changes, job changes and mass power actions.
- Forced shutdown and forced reboot are like pulling the power cord: unsaved data in the guests is lost.
- Live migration on XCP-ng needs the VM's disks on shared storage. With local disks, use the cross-pool copy or a planned move.
- Prefer API tokens with limited rights to the `root` password where the platform allows it.
- The app never sends your data anywhere except the servers you connect to.

### Contributing — help is welcome!

**We will be happy to be helped by anyone who wants to.** Every contribution counts, big or small:

- **Try it and report what you find:** bugs, odd behaviour, ideas. Open an [issue](../../issues).
- **Test on your platform:** especially Windows, older XenServer releases and Proxmox VE versions we have not tried.
- **Improve the code:** pick an issue or propose a feature, then open a pull request. Run `cargo test` before sending it.
- **Improve the documentation:** guides, screenshots, translations.

Please keep pull requests focused on one change. Never include passwords, addresses or data of real infrastructure in issues, logs or screenshots.

### Download

Ready-made packages are on the **[Releases](../../releases)** page:

| Platform | File | Notes |
|---|---|---|
| Debian 12+ / Ubuntu 22.04+ (amd64) | `inxpire-xcp-control_<version>_amd64.deb` | `sudo apt install ./inxpire-xcp-control_<version>_amd64.deb` |
| macOS (Apple Silicon + Intel) | `inXpire-Hypervisor-Control-<version>.dmg` | Ad-hoc signed, not notarized: the first time, right-click the app → *Open*. |
| Windows (x64) | `inxpire-xcp-control.exe` | Not code-signed: SmartScreen asks for confirmation (*More info → Run anyway*). Cross-compiled; less tested than Linux and macOS. |

Each release lists the SHA-256 checksums in `SHA256SUMS.txt`.

### Build from source

Requirements: Rust (stable). On Linux also `build-essential pkg-config libx11-dev libxcursor-dev libxrandr-dev libxi-dev libvulkan-dev`.

```bash
cargo build --release             # binary in target/release/
cargo test                        # unit tests
bash package/debian/build-deb.sh  # .deb (Linux; uses Docker to stay compatible with Ubuntu 22.04)
bash package/macos/build-macos.sh # universal .app / .dmg (on macOS)
```

To build for Windows from Linux, run `cargo build --release --target x86_64-pc-windows-gnu` with the mingw-w64 toolchain. See [package/README.md](package/README.md).

### Status

It is tested on real XCP-ng pools with Xen Orchestra and on a Proxmox VE test cluster. It is still young software: cross-pool copy and the HA configuration have not been tried on production pools yet.

### Credits

Thanks to the projects this app builds on. [CREDITS.md](CREDITS.md) has the full details, licenses and the documentation used:

- **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)** (BSD-2-Clause) is the inspiration and reference for the layout and workflows. It derives from Citrix XenCenter / XenAdmin, and its license is kept in [LICENSES/XenAdmin-BSD-2-Clause.txt](LICENSES/XenAdmin-BSD-2-Clause.txt).
- **[XCP-ng](https://xcp-ng.org)** (Xen: GPL-2.0, XAPI: LGPL-2.1 with linking exception) is managed through the XAPI JSON-RPC interface.
- **[Xen Orchestra](https://xen-orchestra.com)** by Vates ([source](https://github.com/vatesfr/xen-orchestra), AGPL-3.0-or-later) provides the backup integration through its JSON-RPC API.
- **[Proxmox VE](https://www.proxmox.com/en/products/proxmox-virtual-environment/overview)** and **[Proxmox Backup Server](https://www.proxmox.com/en/products/proxmox-backup-server/overview)** (AGPL-3.0) are managed through the Proxmox VE REST API.
- The Rust crates used are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). A patched copy of `egui-winit` is in `vendor/` (see `vendor/egui-winit/PATCH.md`).

This app is only a network client of those APIs. It does not include or link their code, so their GPL / LGPL / AGPL licenses do not apply to it. It is independent and not affiliated with XCP-ng, Vates, Citrix / Cloud Software Group or Proxmox Server Solutions. All trademarks belong to their owners.

### License

BSD-2-Clause — see [LICENSE](LICENSE). © 2026 inXpire S.r.l.

---

## Italiano

**inXpire Hypervisor Control** gestisce l'infrastruttura di virtualizzazione da un'unica applicazione desktop veloce, senza browser e senza installare nulla sui server.

- **Una console per due piattaforme.** I pool XCP-ng / XenServer e i cluster Proxmox VE stanno uno accanto all'altro nello stesso albero, con le stesse tab e le stesse azioni.
- **Familiare da subito.** L'impostazione segue **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)**, la continuazione comunitaria di Citrix XenCenter: albero dell'infrastruttura a sinistra, tab di dettaglio a destra.
- **Backup inclusi.** Legge e comanda i backup di Xen Orchestra per XCP-ng, e vzdump / Proxmox Backup Server per Proxmox VE: stato per VM, ripristini, singoli file, job pianificati e retention.
- **Un solo eseguibile.** Circa 20 MB, nativo su Linux, Windows e macOS.
- **Sicuro per impostazione.** I certificati TLS vengono pinnati alla prima connessione, dopo la conferma dell'impronta. Le password salvate sono cifrate con una chiave custodita nel portachiavi del sistema operativo.
- **Open source.** Licenza BSD-2-Clause. L'app parla solo con le API pubbliche di XAPI, Xen Orchestra e Proxmox VE.

È realizzata da [inXpire](https://www.inxpire.it) per il proprio lavoro quotidiano di amministrazione sistemi e condivisa con la comunità.

### Screenshot

| Pool XCP-ng | Reti (velocità / duplex delle schede) |
|---|---|
| ![Pool XCP-ng](docs/screenshots/xcp-pool.png) | ![Reti](docs/screenshots/xcp-networking.png) |
| **Backup Xen Orchestra** | **Backup Proxmox VE** |
| ![Backup Xen Orchestra](docs/screenshots/xo-backups.png) | ![Backup Proxmox VE](docs/screenshots/pve-backups.png) |
| **Snapshot Proxmox VE** | |
| ![Snapshot Proxmox VE](docs/screenshots/pve-snapshots.png) | |

Screenshot realizzati con dati di esempio (nessuna infrastruttura reale).

### Guida alle funzioni

#### Connessione

- **Aggiungere un pool o un cluster:** *File → Add Server...*.
  - **XCP-ng / XenServer:** indicare l'indirizzo del master del pool e un account XAPI. Di solito `root`.
  - **Proxmox VE:** scegliere *Proxmox VE*. Usare `root@pam` con la password (e il codice TOTP se l'account lo prevede), oppure un token API `utente@pve!tokenid`.
- **Più pool insieme:** ogni connessione resta aperta mentre se ne aggiungono altre.
- **Connessioni salvate:** *File → Connect to Saved Pool*. Quelle con "auto connect" si aprono all'avvio.
- **Prima connessione:** l'app mostra l'impronta del certificato del server. Va confrontata con quella del server e confermata. Da quel momento un certificato diverso blocca la connessione.

#### Albero dell'infrastruttura

- **Contenuto:** pool / cluster, poi host / nodi, poi VM e container, poi storage e reti. Storage e Networks partono chiusi.
- **Pallini colorati:**
  - accanto al pool, lo stato della connessione;
  - accanto alla VM, lo stato di accensione;
  - lo scudo 🛡, l'ultimo backup.
- **Tasto destro** su qualunque elemento per le sue azioni.
- **Clic sul task nella barra di stato**: elenca i task in corso di tutti i pool collegati, con l'avanzamento. Clic su un titolo per ordinare, anche nella scheda *Tasks*; *Hide tasks at 0%* toglie quelli fermi a zero (non su Proxmox, che non comunica l'avanzamento).
- **Ctrl+F** filtra l'albero per nome.

#### Accendere e spegnere le VM

- **Una VM:** selezionarla e usare la barra (*Start*, *Shut Down*, *Reboot*, *Suspend*, *Resume*), il menu *VM* o il tasto destro.
- **Più VM:**
  - **Ctrl+clic** (Cmd su macOS) aggiunge o toglie una VM.
  - **Shift+clic** seleziona un intervallo.
  - I pulsanti della barra mostrano su quante VM agiranno. Il tasto destro su una VM selezionata offre anche le versioni forzate.
  - Una conferma elenca le VM coinvolte e salta quelle già nello stato richiesto. Le chiamate partono in parallelo.

#### Spostare e copiare le VM (drag & drop)

Trascinare una VM dall'albero e rilasciarla:

| Rilasciata su | Cosa succede |
|---|---|
| Un altro host / nodo dello stesso pool o cluster | La sposta, dopo una conferma. Su XCP-ng: migrazione live se accesa (serve storage condiviso), host di riferimento se spenta. Su Proxmox VE: migrazione online per le VM, migrazione con riavvio per i container accesi. |
| Un altro pool XCP-ng, o un suo host | Apre *Copy VM to another pool*. Si scelgono storage e rete; MAC nuovi a scelta. |
| Un pool / cluster in cui c'è Proxmox VE | Non supportato: la destinazione diventa rossa e spiega il motivo. |

#### Console

- **Tab Console:** apre la console VNC della VM, del container o della control domain dell'host (dom0 / shell del nodo).
- **Incolla nella console** (pulsante o Ctrl+Shift+V): digita il testo degli appunti tasto per tasto, quindi funziona anche al login. Va scelto il layout di tastiera impostato nella VM (US o italiano).
- **Finestre separate:** *Undock* apre una console o una sessione Remote in una finestra propria, per averne più di una in vista; SSH si apre anche nel terminale di sistema.
- **Tag dei Remote:** il pulsante 🏷 della tab Remote elenca i tag in uso, per mostrare solo le connessioni che hanno quelli scelti; un clic su un `#tag` nell'albero fa lo stesso, e `#testo` nella ricerca guarda solo i tag. *Reachable only* nasconde le macchine la cui porta non risponde. I tag si aggiungono o tolgono nei dettagli, in *Edit* o col tasto destro.
- **Guest agent:** la tab General mostra se i guest tools XCP-ng / QEMU guest agent sono attivi; li confronta con la versione corrente letta dai repository ufficiali e segnala le VM con agent assente o precedente. Li installa o li aggiorna con il login salvato in Remote: via SSH su Linux, via WinRM su Windows (dopo uno snapshot, senza riavviare la VM).
- **Tastiera:** i tasti viaggiano come tasti fisici, quindi le tastiere non americane funzionano.
- **Proporzioni:** restano corrette quando si ridimensiona la finestra.
- **Ctrl+Alt+Del:** *VM → Send Ctrl+Alt+Del*.

#### Performance, task e log

- **Tab Performance:** grafici di CPU, memoria, dischi e rete dall'RRD dell'host (XCP-ng) o da `rrddata` (Proxmox VE). La frequenza di aggiornamento si può cambiare.
- **Tab Tasks:** operazioni in corso con avanzamento, ora di inizio e fine stimata.
- **Tab History:** tutto quello che l'app ha fatto, con l'esito.

#### Snapshot

- **Tab Snapshots:** creare, ripristinare ed eliminare snapshot; su Proxmox VE anche creare un nuovo guest da uno snapshot.
- Prima di un ripristino l'app può fare uno snapshot di sicurezza dello stato attuale.

#### Backup

- **XCP-ng con Xen Orchestra:** nella tab *Backups* si collega lo Xen Orchestra che fa i backup del pool, con password + codice 2FA oppure token. Da lì si può:
  - vedere lo stato dei backup di ogni VM e i punti di ripristino;
  - ripristinare una VM come nuova VM, anche con MAC nuovi;
  - ripristinare singoli file;
  - creare, modificare ed eliminare job di backup con pianificazioni cron e retention. I job smart-mode e di replica mantengono la loro selezione.
- **Proxmox VE:** nella tab *Backups* si può:
  - lanciare subito un backup vzdump;
  - ripristinare un backup come nuovo guest;
  - gestire i job pianificati con retention (`prune-backups`), compresi quelli su "tutte le VM";
  - usare gli storage Proxmox Backup Server, compreso il ripristino di singoli file.

#### Alta affidabilità, storage e reti

- **Alta affidabilità:** *Pool → High Availability...* (XCP-ng) oppure *Pool → Proxmox HA...*.
- **Tab Storage:** repository, dischi e occupazione. Menu *Storage*: nuovo SR, rescan, collega / scollega.
- **Tab Networking:**
  - reti e schede fisiche, con i tag VLAN;
  - velocità e duplex reali dove la scheda li fornisce;
  - IP reali dei guest (guest agent / LXC).

#### Amministrazione XCP-ng / XenServer

- Finestra **XCP-ng administration** (menu *Pool*, *Server* e *VM*):
  - *Pool*: alert (filtro per priorità, archiviazione), reti (VLAN, bond, SR-IOV dove supportato), accessi (ruoli, utenti e gruppi Active Directory, autenticazione esterna), certificati, hardware (PCI / GPU / USB).
  - *Server*: manutenzione (controlla quali VM bloccano l'evacuazione, poi evacua e disabilita l'host), aggiornamenti (verifica e installazione con `updater.py`; il riavvio dell'host resta manuale), log dell'host, passthrough USB.
  - *VM*: opzioni della VM (vTPM su XCP-ng 8.3 con VM UEFI, appartenenza a una vApp), spostamento di un disco su un altro SR, pianificazione degli snapshot (VMSS), vApp.
- **Properties della VM**: socket e core per socket, vCPU attive, peso / limite / maschera CPU, firmware, Secure Boot, ordine di boot, avvio automatico, ritardo di avvio, priorità HA, home server, protezione da eliminazione / spegnimento / migrazione, tipo di NIC, VGA e memoria video, virtualizzazione annidata, Viridian, driver da Windows Update, shadow memory, SR di sospensione. Vengono inviate solo le impostazioni cambiate.
- *Restart Toolstack* (menu *Server*, o tasto destro su un host) esegue `host.restart_agent`; *Add VLAN* crea la rete e la VLAN sulla scheda scelta.
- Ogni azione distruttiva chiede conferma. Riavvio e spegnimento di un host elencano le VM accese su di esso; su XCP-ng l'host entra in manutenzione, le VM vengono migrate o spente (a scelta), poi si riavvia o si spegne. Se un passaggio fallisce, l'host resta acceso e il motivo viene mostrato.

#### Amministrazione Proxmox VE

- **Guest** (menu *VM* e tasto destro nell'albero):
  - clone (completo, o linked da un template, verso un altro nodo o storage), conversione in template, eliminazione con i dischi;
  - nuovo guest da uno snapshot (tab *Snapshots*);
  - *Proxmox Guest Tools*: avvio al boot e ordine di avvio, protezione, tag, spostamento di un disco su un altro storage, firewall del guest (on / off, regole);
  - hardware: tipo di CPU, socket / NUMA, SeaBIOS o UEFI (con il disco EFI), i440fx / q35, display, passthrough PCI e USB (dispositivi dell'host o mapping del cluster);
  - cloud-init (utente, password, chiavi SSH, IP, DNS, drive, rigenerazione), guest agent QEMU (sistema operativo, file system, fstrim, freeze / thaw, esecuzione di un comando con il suo output);
  - dischi inutilizzati (eliminazione), riassegnazione di un disco a un altro guest, migrazione verso un altro cluster Proxmox.
- **Pool → Proxmox Administration...** (anche dal menu del nodo), in tre gruppi:
  - *Nodo*: aggiornamenti (elenco, refresh dell'indice, **installazione** nella console del nodo), servizi, syslog, certificati e ordine / rinnovo ACME, dischi fisici con SMART, ZFS / LVM / LVM-thin (creazione, wipe, GPT), DNS / fuso orario / `/etc/hosts` / subscription, interfacce di rete (bridge, bond, VLAN, apply / revert), avvio / arresto / migrazione di tutti i guest, download da URL;
  - *Storage*: contenuto (eliminazione, note, protezione), prune dei backup (prima la simulazione), upload di ISO / template dal PC, catalogo dei template di container, definizioni degli storage (directory, NFS, SMB, Proxmox Backup Server);
  - *Cluster*: replica, pool di risorse, gruppi HA (e regole PVE 9), utenti / gruppi / permessi / token API, SDN (zone, VNet, subnet), target di notifica e server di metriche, mapping PCI / USB, stato di Ceph e firewall del cluster (sola lettura), log del cluster, opzioni del datacenter, elenco dei task con i log.
  - Ogni azione distruttiva chiede conferma; le interfacce che portano l'indirizzo di gestione del nodo non si possono eliminare.
- Copertura dell'API di Proxmox VE e cosa manca ancora: [docs/PROXMOX_FEATURE_MAP.md](docs/PROXMOX_FEATURE_MAP.md).

#### Aspetto

- **Menu Theme** (in alto a destra, o *View > Theme*): sette palette di colori e l'aspetto precedente (*Legacy*), ognuno chiaro o scuro.
- **Glass:** pannelli traslucidi sul globo inXpire, attivo per default; si spegne nello stesso menu. La percentuale accanto regola quanto il globo traspare dai pannelli (0% = opachi, 60% = valore normale). Non disponibile in Legacy.
- **Dimensione dei caratteri:** *A-* e *A+* nello stesso menu, dall'80% al 200%: testo e interfaccia crescono insieme, e la risoluzione delle sessioni remote non cambia. Anche con Ctrl + e Ctrl -, fuori dalle console.
- La scelta vale solo per questo PC: non fa parte della configurazione condivisa.

### Linee guida per un uso sicuro

- Provare ogni operazione di scrittura prima su macchine non critiche: ripristini, migrazioni, modifiche HA e ai job, azioni massive di accensione.
- Spegnimento e riavvio forzati equivalgono a staccare la spina: i dati non salvati nei guest si perdono.
- La migrazione live su XCP-ng richiede i dischi della VM su storage condiviso. Con dischi locali usare la copia tra pool o uno spostamento pianificato.
- Dove la piattaforma lo consente, preferire token API con diritti limitati alla password di `root`.
- L'app non invia i dati da nessuna parte, se non ai server a cui ci si collega.

### Contribuire — ogni aiuto è benvenuto!

**Saremo felici di essere aiutati da chiunque voglia.** Ogni contributo conta, grande o piccolo:

- **Provarla e segnalare cosa si trova:** bug, comportamenti strani, idee. Aprire una [issue](../../issues).
- **Provarla sulla propria piattaforma:** soprattutto Windows, versioni di XenServer più vecchie e versioni di Proxmox VE che non abbiamo provato.
- **Migliorare il codice:** scegliere una issue o proporre una funzione, poi aprire una pull request. Prima di inviarla eseguire `cargo test`.
- **Migliorare la documentazione:** guide, screenshot, traduzioni.

Ogni pull request dovrebbe riguardare una sola modifica. Non inserire mai password, indirizzi o dati di infrastrutture reali in issue, log o screenshot.

### Download

I pacchetti pronti sono nella pagina **[Releases](../../releases)**:

| Piattaforma | File | Note |
|---|---|---|
| Debian 12+ / Ubuntu 22.04+ (amd64) | `inxpire-xcp-control_<versione>_amd64.deb` | `sudo apt install ./inxpire-xcp-control_<versione>_amd64.deb` |
| macOS (Apple Silicon + Intel) | `inXpire-Hypervisor-Control-<versione>.dmg` | Firma ad-hoc, non notarizzata: la prima volta clic destro sull'app → *Apri*. |
| Windows (x64) | `inxpire-xcp-control.exe` | Senza firma: SmartScreen chiede conferma (*Ulteriori informazioni → Esegui comunque*). Compilato da Linux, meno collaudato di Linux e macOS. |

Ogni release riporta i checksum SHA-256 in `SHA256SUMS.txt`.

### Compilare dai sorgenti

Serve Rust (stable). Su Linux servono anche `build-essential pkg-config libx11-dev libxcursor-dev libxrandr-dev libxi-dev libvulkan-dev`.

```bash
cargo build --release             # eseguibile in target/release/
cargo test                        # test unitari
bash package/debian/build-deb.sh  # pacchetto .deb (Linux; usa Docker per restare compatibile con Ubuntu 22.04)
bash package/macos/build-macos.sh # .app / .dmg universale (su macOS)
```

Per compilare per Windows da Linux: `cargo build --release --target x86_64-pc-windows-gnu` con mingw-w64. Dettagli in [package/README.md](package/README.md).

### Stato

È provata su pool XCP-ng reali con Xen Orchestra e su un cluster Proxmox VE di test. È comunque un software giovane: la copia tra pool e la configurazione HA non sono ancora state provate su pool di produzione.

### Ringraziamenti

Grazie ai progetti su cui si basa questa app. Dettagli, licenze e documentazione usata sono in [CREDITS.md](CREDITS.md):

- **[XCP-ng Center](https://github.com/xcp-ng/xenadmin)** (BSD-2-Clause) è la fonte di ispirazione e il riferimento per impostazione e flussi di lavoro. Deriva da Citrix XenCenter / XenAdmin; la sua licenza è conservata in [LICENSES/XenAdmin-BSD-2-Clause.txt](LICENSES/XenAdmin-BSD-2-Clause.txt).
- **[XCP-ng](https://xcp-ng.org)** (Xen: GPL-2.0, XAPI: LGPL-2.1 con eccezione di linking) è gestito tramite l'interfaccia XAPI JSON-RPC.
- **[Xen Orchestra](https://xen-orchestra.com)** di Vates ([sorgenti](https://github.com/vatesfr/xen-orchestra), AGPL-3.0-or-later) fornisce l'integrazione dei backup tramite le sue API JSON-RPC.
- **[Proxmox VE](https://www.proxmox.com/en/products/proxmox-virtual-environment/overview)** e **[Proxmox Backup Server](https://www.proxmox.com/en/products/proxmox-backup-server/overview)** (AGPL-3.0) sono gestiti tramite le API REST di Proxmox VE.
- Le librerie Rust usate sono elencate in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Una copia modificata di `egui-winit` è in `vendor/` (vedi `vendor/egui-winit/PATCH.md`).

L'app è solo un client di rete di queste API: non ne include né collega il codice, quindi le licenze GPL / LGPL / AGPL non si applicano. Il progetto è indipendente e non è affiliato a XCP-ng, Vates, Citrix / Cloud Software Group o Proxmox Server Solutions. I marchi appartengono ai rispettivi proprietari.

### Licenza

BSD-2-Clause — vedi [LICENSE](LICENSE). © 2026 inXpire S.r.l.

---

### ⬇ Download — version 0.9.72

| Platform / Piattaforma | Direct link / Link diretto |
|---|---|
| Debian / Ubuntu (amd64) | [inxpire-xcp-control_0.9.72_amd64.deb](https://github.com/cybercecco/hypervisor-control/releases/download/v0.9.72/inxpire-xcp-control_0.9.72_amd64.deb) |
| macOS (Apple Silicon + Intel) | [inXpire-Hypervisor-Control-0.9.72.dmg](https://github.com/cybercecco/hypervisor-control/releases/download/v0.9.72/inXpire-Hypervisor-Control-0.9.72.dmg) |
| Windows (x64) | [inxpire-xcp-control.exe](https://github.com/cybercecco/hypervisor-control/releases/download/v0.9.72/inxpire-xcp-control.exe) |
| Checksums | [SHA256SUMS.txt](https://github.com/cybercecco/hypervisor-control/releases/download/v0.9.72/SHA256SUMS.txt) |

All versions / Tutte le versioni: [Releases](https://github.com/cybercecco/hypervisor-control/releases)
