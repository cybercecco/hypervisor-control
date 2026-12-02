# Credits, licenses and sources / Ringraziamenti, licenze e fonti

[English](#english) · [Italiano](#italiano)

---

## English

inXpire Hypervisor Control would not exist without the projects below. Thank you to their authors, maintainers and communities.

### Projects

| Project | Link | License | How this project relates to it |
|---|---|---|---|
| **XCP-ng Center** (continuation of Citrix XenCenter / XenAdmin) | <https://github.com/xcp-ng/xenadmin> | BSD-2-Clause | The inspiration and reference: layout, workflows, wording of many dialogs. The BSD-2-Clause notice is kept in [LICENSES/XenAdmin-BSD-2-Clause.txt](LICENSES/XenAdmin-BSD-2-Clause.txt). The Rust code is a new implementation; no icons or images were copied. |
| **XCP-ng** | <https://xcp-ng.org> · <https://github.com/xcp-ng> | Xen hypervisor: GPL-2.0 · XAPI toolstack: LGPL-2.1 with static/dynamic linking exception | The platform this app manages, through the XAPI JSON-RPC interface over the network. No XCP-ng code is included or linked. |
| **Xen Orchestra** (Vates) | <https://xen-orchestra.com> · <https://github.com/vatesfr/xen-orchestra> | AGPL-3.0-or-later | Backup status, restores, file-level restore and backup jobs use the XO JSON-RPC API over the network. No Xen Orchestra code is included. |
| **Proxmox VE** | <https://www.proxmox.com/en/products/proxmox-virtual-environment/overview> · <https://git.proxmox.com> | AGPL-3.0 | Clusters, guests, console, graphs, backups and HA use the Proxmox VE REST API (`/api2/json`) and its VNC websocket. No Proxmox code is included. |
| **Proxmox Backup Server** | <https://www.proxmox.com/en/products/proxmox-backup-server/overview> | AGPL-3.0 | PBS storages and file-level restore are reached through the Proxmox VE API. No PBS code is included. |

**License assessment.** This project is licensed BSD-2-Clause. It talks to XCP-ng, Xen Orchestra, Proxmox VE and PBS only as a network client of their public APIs; it does not copy, link or ship their code, so their copyleft licenses (GPL / LGPL / AGPL) do not extend to it. The only upstream whose material served as a design reference is XCP-ng Center, whose BSD-2-Clause terms are honoured by keeping its copyright notice and license text with the sources and the packages. Rust dependencies and their licenses are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md); a patched copy of `egui-winit` (MIT / Apache-2.0) is in `vendor/`.

### Documentation and specifications used

- XenAPI reference — <https://xapi-project.github.io/xen-api/>
- XCP-ng documentation — <https://docs.xcp-ng.org>
- Xen Orchestra documentation — <https://docs.xen-orchestra.com>
- Proxmox VE API viewer — <https://pve.proxmox.com/pve-docs/api-viewer/>
- Proxmox VE administration guide — <https://pve.proxmox.com/pve-docs/>
- Proxmox Backup Server documentation — <https://pbs.proxmox.com/docs/>
- The RFB (VNC) protocol, RFC 6143 — <https://www.rfc-editor.org/rfc/rfc6143> and the community specification with the QEMU extensions — <https://github.com/rfbproto/rfbproto>
- The WebSocket protocol, RFC 6455 — <https://www.rfc-editor.org/rfc/rfc6455>

### Trademarks

XCP-ng and Xen Orchestra are trademarks of Vates. Proxmox is a registered trademark of Proxmox Server Solutions GmbH. Xen is a trademark of the Linux Foundation. Citrix, XenCenter and XenServer are trademarks of Cloud Software Group, Inc. This project is independent and is not affiliated with, endorsed or sponsored by any of them.

---

## Italiano

inXpire Hypervisor Control non esisterebbe senza i progetti qui sotto. Grazie ai loro autori, ai manutentori e alle comunità.

### Progetti

| Progetto | Link | Licenza | Rapporto con questo progetto |
|---|---|---|---|
| **XCP-ng Center** (continuazione di Citrix XenCenter / XenAdmin) | <https://github.com/xcp-ng/xenadmin> | BSD-2-Clause | Fonte di ispirazione e riferimento: impostazione, flussi di lavoro, testi di molte finestre. L'avviso BSD-2-Clause è conservato in [LICENSES/XenAdmin-BSD-2-Clause.txt](LICENSES/XenAdmin-BSD-2-Clause.txt). Il codice Rust è una nuova implementazione; non sono state copiate icone o immagini. |
| **XCP-ng** | <https://xcp-ng.org> · <https://github.com/xcp-ng> | Hypervisor Xen: GPL-2.0 · toolstack XAPI: LGPL-2.1 con eccezione di linking | La piattaforma gestita dall'app, tramite l'interfaccia XAPI JSON-RPC in rete. Nessun codice di XCP-ng è incluso o collegato. |
| **Xen Orchestra** (Vates) | <https://xen-orchestra.com> · <https://github.com/vatesfr/xen-orchestra> | AGPL-3.0-or-later | Stato dei backup, ripristini, ripristino di file e job di backup usano le API JSON-RPC di XO in rete. Nessun codice di Xen Orchestra è incluso. |
| **Proxmox VE** | <https://www.proxmox.com/en/products/proxmox-virtual-environment/overview> · <https://git.proxmox.com> | AGPL-3.0 | Cluster, guest, console, grafici, backup e HA usano le API REST di Proxmox VE (`/api2/json`) e il suo websocket VNC. Nessun codice di Proxmox è incluso. |
| **Proxmox Backup Server** | <https://www.proxmox.com/en/products/proxmox-backup-server/overview> | AGPL-3.0 | Storage PBS e ripristino di file passano dalle API di Proxmox VE. Nessun codice di PBS è incluso. |

**Valutazione delle licenze.** Questo progetto è distribuito con licenza BSD-2-Clause. Comunica con XCP-ng, Xen Orchestra, Proxmox VE e PBS solo come client di rete delle loro API pubbliche; non ne copia, collega o distribuisce il codice, quindi le loro licenze copyleft (GPL / LGPL / AGPL) non si estendono a questo progetto. L'unico progetto usato come riferimento di design è XCP-ng Center: i termini BSD-2-Clause sono rispettati conservando avviso di copyright e testo della licenza nei sorgenti e nei pacchetti. Le dipendenze Rust e le loro licenze sono in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md); una copia modificata di `egui-winit` (MIT / Apache-2.0) è in `vendor/`.

### Documentazione e specifiche usate

- Riferimento XenAPI — <https://xapi-project.github.io/xen-api/>
- Documentazione XCP-ng — <https://docs.xcp-ng.org>
- Documentazione Xen Orchestra — <https://docs.xen-orchestra.com>
- API viewer di Proxmox VE — <https://pve.proxmox.com/pve-docs/api-viewer/>
- Guida di amministrazione Proxmox VE — <https://pve.proxmox.com/pve-docs/>
- Documentazione Proxmox Backup Server — <https://pbs.proxmox.com/docs/>
- Protocollo RFB (VNC), RFC 6143 — <https://www.rfc-editor.org/rfc/rfc6143> e la specifica della comunità con le estensioni QEMU — <https://github.com/rfbproto/rfbproto>
- Protocollo WebSocket, RFC 6455 — <https://www.rfc-editor.org/rfc/rfc6455>

### Marchi

XCP-ng e Xen Orchestra sono marchi di Vates. Proxmox è un marchio registrato di Proxmox Server Solutions GmbH. Xen è un marchio della Linux Foundation. Citrix, XenCenter e XenServer sono marchi di Cloud Software Group, Inc. Questo progetto è indipendente e non è affiliato, approvato o sponsorizzato da nessuno di loro.
