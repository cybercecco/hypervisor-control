# Proxmox VE — mappa delle funzionalità

Confronto tra il client Proxmox dell'app (`src/pve/`) e l'API di Proxmox VE 8.x
(<https://pve.proxmox.com/pve-docs/api-viewer/>). Base: versione 0.9.22.

Legenda priorità: **P1** = operazione quotidiana di una console di amministrazione,
**P2** = utile e frequente, **P3** = specialistica o rara (resta alla web UI).
Stato: ✅ già presente · 🆕 aggiunta in 0.9.23 · ⏳ non ancora implementata.

## 1. Inventario: cosa usa già l'app (0.9.22)

| Area | Endpoint | Dove nella UI |
|---|---|---|
| Login | `POST /access/ticket` (password, TOTP), token `PVEAPIToken`, rinnovo ticket | Dialog *Add Server* |
| Versione | `GET /version`, `GET /nodes/{n}/version` | Tab *General* |
| Inventario | `GET /cluster/resources`, `GET /cluster/status`, `GET /nodes/{n}/status`, `GET /nodes/{n}/network` | Albero, *General*, *Networking* |
| Config guest | `GET/POST /nodes/{n}/{qemu,lxc}/{id}/config` (nome, descrizione, core, memoria/balloon, dischi, NIC) | *Properties*, *Memory*, *Storage*, *Networking* |
| IP guest | `GET .../qemu/{id}/agent/network-get-interfaces`, `GET .../lxc/{id}/interfaces` | *General*, *Networking* |
| Power | `POST .../status/{start,shutdown,stop,reboot,reset,suspend,resume}` (singolo e multiplo) | Menu VM, albero, toolbar |
| Nodo | `POST /nodes/{n}/status` (`reboot`, `shutdown`) | Menu Server |
| Snapshot | `GET/POST .../snapshot`, `POST .../snapshot/{s}/rollback`, `DELETE .../snapshot/{s}` | Tab *Snapshots* |
| Migrazione | `POST .../migrate` (online / with-local-disks / restart per CT) | Drag&drop nell'albero, menu contestuale |
| Dischi | `POST config` (nuovo `scsiN`/`mpN`, `delete`, eject CD), `PUT .../resize` | Tab *Storage* |
| NIC | `POST config` (`netN`: bridge, MAC, MTU, `link_down`, rimozione) | Tab *Networking* |
| Nuovo guest | `POST /nodes/{n}/qemu`, `POST /nodes/{n}/lxc`, `GET /cluster/nextid` | *New VM / CT* |
| Storage | `GET /nodes/{n}/storage/{s}/content`, `GET /storage/{s}` | Tab *Backups*, *New VM* |
| Backup | `POST /nodes/{n}/vzdump`, restore via `POST qemu`/`lxc` con `archive`/`restore=1` | Tab *Backups* |
| Job di backup | `GET/POST/PUT/DELETE /cluster/backup` (schedule, retention) | Tab *Backups* |
| File restore PBS | `GET .../file-restore/list`, `GET .../file-restore/download` | Dialog *Browse backup* |
| HA | `GET/POST/PUT/DELETE /cluster/ha/resources`, `GET /cluster/ha/groups`, `GET /cluster/ha/status/current` | *Pool → Proxmox HA* |
| Metriche | `GET /nodes/{n}/rrddata`, `GET .../{qemu,lxc}/{id}/rrddata` | Tab *Performance* |
| Task | `GET /cluster/tasks`, `GET /nodes/{n}/tasks/{upid}/status` | Tab *Tasks*, barra di stato |
| Console | `POST .../vncproxy`, `GET .../vncwebsocket`, shell del nodo (`/nodes/{n}/vncshell`) | Tab *Console* |

## 2. Funzionalità mancanti

### Guest (VM / container)

| Funzionalità | Endpoint | Pri | Dove nella UI | Stato |
|---|---|---|---|---|
| Eliminare guest | `DELETE /nodes/{n}/{t}/{id}?purge=1&destroy-unreferenced-disks=1` | P1 | Menu VM / albero → *Delete* (conferma) | 🆕 |
| Clone (full / linked, altro nodo, altro storage) | `POST .../{t}/{id}/clone` (`newid`, `name`/`hostname`, `target`, `full`, `storage`, `snapname`) | P1 | *Proxmox guest tools → Clone*, menu VM / albero | 🆕 |
| Converti in template | `POST .../{t}/{id}/template` | P1 | Menu VM / albero | 🆕 |
| Nuovo guest da snapshot | `POST .../clone` con `snapname` | P2 | Tab *Snapshots → New VM from snapshot* | 🆕 |
| Descrizione snapshot | `PUT .../snapshot/{s}/config` | P3 | Tab *Snapshots → Edit* | 🆕 |
| Snapshot da menu / albero | `POST .../snapshot` | P1 | Menu VM / albero → *Take Snapshot* | 🆕 (era solo nel tab) |
| Opzioni: avvio al boot, ordine di avvio, protezione, tag | `PUT .../config` (`onboot`, `startup`, `protection`, `tags`) | P1 | *Proxmox guest tools → Options* | 🆕 |
| Spostare un disco su altro storage | `POST .../qemu/{id}/move_disk`, `POST .../lxc/{id}/move_volume` | P1 | *Proxmox guest tools → Move disk* | 🆕 |
| Firewall del guest (on/off, regole) | `GET/PUT .../firewall/options`, `GET/POST/DELETE .../firewall/rules[/{pos}]` | P2 | *Proxmox guest tools → Firewall* | 🆕 |
| Pool di risorse del guest | `PUT /pools/{pool}` (`vms`, `delete`) | P2 | *Proxmox administration → Pools* | 🆕 |
| Hardware avanzato (CPU type, BIOS/UEFI, machine, PCI/USB passthrough, cloud-init) | `PUT .../config` | P2 | Dialog *Properties* | ⏳ |
| Cloud-init (utente, chiavi SSH, IP) | `PUT .../config` (`ciuser`, `sshkeys`, `ipconfigN`), `PUT .../cloudinit` | P2 | *Properties* / New VM | ⏳ |
| Unlink / riassegna disco ad altro guest | `PUT .../unlink`, `POST .../move_disk` con `target-vmid` | P3 | Tab *Storage* | ⏳ |
| Comandi guest agent (fsfreeze, exec, file) | `POST .../agent/*` | P3 | — | ⏳ |
| Migrazione remota tra cluster | `POST .../remote_migrate` (sperimentale) | P3 | — | ⏳ |

### Nodi

| Funzionalità | Endpoint | Pri | Dove nella UI | Stato |
|---|---|---|---|---|
| Aggiornamenti disponibili + refresh indice | `GET /nodes/{n}/apt/update`, `POST /nodes/{n}/apt/update` | P1 | *Proxmox administration → Updates* | 🆕 |
| Upgrade dei pacchetti | solo da shell (`apt dist-upgrade` / `vncshell` con `cmd=upgrade`) | P1 | *Updates* → apre la shell del nodo | ⏳ (nota nella UI) |
| Servizi del nodo (stato, start/stop/restart) | `GET /nodes/{n}/services`, `POST /nodes/{n}/services/{s}/{start,stop,restart,reload}` | P1 | *Proxmox administration → Services* | 🆕 |
| Log di sistema | `GET /nodes/{n}/syslog?limit=` (o `/journal`) | P2 | *Proxmox administration → Syslog* | 🆕 |
| Certificati (scadenza) | `GET /nodes/{n}/certificates/info` | P2 | *Proxmox administration → Certificates* | 🆕 |
| ACME (ordine / rinnovo certificati) | `POST/PUT /nodes/{n}/certificates/acme/certificate`, `/cluster/acme/*` | P3 | *Certificates* | ⏳ |
| Annullare un task | `DELETE /nodes/{n}/tasks/{upid}` | P1 | Tab *Tasks → Cancel* | 🆕 |
| Log di un task | `GET /nodes/{n}/tasks/{upid}/log` | P2 | Tab *Tasks* | ⏳ |
| Start/stop di massa | `POST /nodes/{n}/startall`, `/stopall`, `/migrateall` | P2 | Menu Server | ⏳ |
| Manutenzione HA del nodo | solo CLI (`ha-manager crm-command node-maintenance`) | P2 | — | ⏳ (non esposto in REST) |
| Dischi fisici, SMART, ZFS/LVM | `GET /nodes/{n}/disks/list`, `/disks/smart`, `/disks/zfs`, `/disks/lvm` | P2 | Nuovo tab *Disks* del nodo | ⏳ |
| DNS, ora, hosts | `GET/PUT /nodes/{n}/dns`, `/time`, `/hosts` | P3 | — | ⏳ |
| Modifica rete del nodo (bridge, bond, VLAN) + apply | `POST/PUT/DELETE /nodes/{n}/network[/{iface}]`, `PUT /nodes/{n}/network` | P3 | Tab *Networking* | ⏳ (rischio di perdere il nodo) |
| Subscription | `GET /nodes/{n}/subscription` | P3 | *General* | ⏳ |

### Storage

| Funzionalità | Endpoint | Pri | Dove nella UI | Stato |
|---|---|---|---|---|
| Scaricare ISO / template da URL | `POST /nodes/{n}/storage/{s}/download-url` (`url`, `filename`, `content`, `checksum`) | P1 | *Proxmox administration → Download to storage* | 🆕 |
| Template CT disponibili (appliance) | `GET /nodes/{n}/aplinfo`, `POST /nodes/{n}/aplinfo` | P2 | *Download to storage* | ⏳ |
| Upload ISO dal PC | `POST /nodes/{n}/storage/{s}/upload` (multipart) | P2 | Tab *Backups* / storage | ⏳ |
| Eliminare volume (backup, ISO) | `DELETE /nodes/{n}/storage/{s}/content/{volid}` | P2 | Tab *Backups* | ⏳ |
| Protezione / note dei backup | `PUT /nodes/{n}/storage/{s}/content/{volid}` (`protected`, `notes`) | P2 | Tab *Backups* | ⏳ |
| Prune manuale | `DELETE /nodes/{n}/storage/{s}/prunebackups` | P3 | Tab *Backups* | ⏳ |
| Definire / modificare storage | `POST/PUT/DELETE /storage[/{s}]` | P3 | — | ⏳ |

### Cluster

| Funzionalità | Endpoint | Pri | Dove nella UI | Stato |
|---|---|---|---|---|
| Replica (lista, stato, crea, elimina, esegui ora) | `GET/POST /cluster/replication`, `DELETE /cluster/replication/{id}`, `GET /nodes/{n}/replication`, `POST /nodes/{n}/replication/{id}/schedule_now` | P1 | *Proxmox administration → Replication* | 🆕 |
| Pool di risorse (lista, crea, elimina, membri) | `GET/POST /pools`, `GET/PUT/DELETE /pools/{id}` | P2 | *Proxmox administration → Pools* | 🆕 |
| Stato Ceph | `GET /cluster/ceph/status` | P2 | *Proxmox administration → Ceph* | 🆕 (sola lettura) |
| Ceph: OSD, pool, monitor | `/nodes/{n}/ceph/*` | P3 | — | ⏳ |
| Firewall del cluster (opzioni, regole, IPSet, alias) | `/cluster/firewall/*` | P2 | *Proxmox administration → Firewall* | 🆕 (sola lettura: abilitarlo può isolare i nodi) |
| Gruppi HA (crea / modifica) | `POST/PUT/DELETE /cluster/ha/groups` (PVE 9: regole `/cluster/ha/rules`) | P2 | *Proxmox HA* | ⏳ |
| Utenti, gruppi, ruoli, ACL, token | `/access/users`, `/access/groups`, `/access/roles`, `/access/acl`, `/access/users/{u}/token` | P2 | *Proxmox administration → Access* | ⏳ |
| SDN (zone, VNet, subnet) | `/cluster/sdn/*` + `PUT /cluster/sdn` | P3 | — | ⏳ |
| Server di metriche (Graphite/InfluxDB) | `/cluster/metrics/server` | P3 | — | ⏳ |
| Notifiche (target, matcher) | `/cluster/notifications/*` | P3 | — | ⏳ |
| Mapping risorse PCI/USB | `/cluster/mapping/*` | P3 | — | ⏳ |
| Log del cluster | `GET /cluster/log` | P3 | — | ⏳ |
| Opzioni datacenter | `GET/PUT /cluster/options` | P3 | — | ⏳ |

## 3. Implementazione (0.9.23)

- **Backend**: `src/pve/admin.rs` contiene i costruttori tipizzati delle chiamate
  (percorso + parametri, coperti da test) e i parser delle risposte. Il worker
  Proxmox riceve due comandi generici: `PveQuery` (lettura, risposta `PveData`)
  e `PveCall` (scrittura; attende l'eventuale UPID, emette `TaskCompleted` e,
  se richiesto, ripete una lettura per aggiornare la finestra).
- **Comandi XAPI riusati**: `VmDestroy`, `VmClone`, `VmCloneSnapshot`,
  `TaskCancel` ora funzionano anche sui cluster Proxmox.
- **UI**: finestra *Proxmox administration* (menu Pool e menu contestuale del
  nodo) e finestra *Proxmox guest tools* (menu VM e menu contestuale del guest).

### Da verificare dall'app (non provato su un cluster reale)

- Membri dei pool: si usa `PUT /pools/{poolid}` (deprecato da PVE 8.1 a favore di
  `PUT /pools` con `poolid`, ancora accettato in 8.x). Se un cluster più recente lo
  rifiuta, passare al nuovo endpoint.
- Ceph: su cluster senza Ceph `GET /cluster/ceph/status` risponde con errore; la UI
  lo mostra come "Ceph non installato".
- Clone da snapshot di una VM: Proxmox lo accetta solo come full clone (l'app usa
  sempre `full=1` in questo caso).
