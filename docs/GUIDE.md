# facterm user guide (0.3)

The left rail opens the tools: Hosts, Files (SFTP), TFTP, **Tunnels**, **Network tools**, **Monitoring**, **Snippets and automation**, **Configuration backups**, **Import**, **Security center**, AI and Settings. Every tool is also in the command palette (`Cmd+P` / `Ctrl+Shift+P`).

## Appearance

Settings → Appearance: theme (System / Light / Dark), **neutral tint** (Graphite, Stone, Carbon), interface size (80–150 %) and terminal font size. The palette is neutral grey; green, orange and red only mark states. All colours come from `crates/facterm/src/theme.rs`; a test checks that no accent is blue and that every text pair meets WCAG AA contrast.

## Importing sessions

Settings → Import → **Import sessions…**, the Hosts screen link, or the Import rail item.

1. Pick a source card (MobaXterm, Remmina, Royal TS / Royal TSX, OpenSSH), or **Detect the format of a file…**.
   - MobaXterm: a `.mxtsessions` export or `MobaXterm.ini`.
   - Remmina: one `.remmina` file or the **profile folder** (`~/.local/share/remmina`). If `remmina.pref` is found, stored passwords can be decrypted.
   - Royal TS / TSX: see the importer notes below for the accepted export formats.
   - OpenSSH: **~/.ssh/config** follows `Include`, applies `Host` inheritance (first value wins) and skips `Match` blocks.
2. The preview lists every session with its folder, type, address and status: *new*, *already saved*, *name exists* or *invalid*. Settings facterm does not use are listed under each session. Unselect anything you do not want.
3. Choose the target folder (default `Imported/<source>`), what to do with existing sessions (**Skip**, **Replace** — keeps your colour and favourite — or **Keep both**), and whether to import passwords the file contains.
4. Import, then read, copy or save the report. It lists what was added, skipped or invalid, the passwords to type again (encrypted by the source app, or not saved), and unsupported settings. It never contains a password.

Jump hosts and gateways are imported as separate sessions and linked. An OpenSSH `ProxyCommand` is **never executed or imported as a command**: `ssh -W` forms become jump hosts, `nc -X`/`connect` forms become SOCKS/HTTP proxies, anything else is reported.

## SSH

- Authentication: password, key file, SSH agent, keyboard-interactive (OTP) — unchanged.
- **Host-key policy** (Settings → SSH): *Ask* (default) shows the fingerprint and waits for *yes* **before any password or key is sent**; *Trust on first use*; *Strict* (only listed keys). A changed key is always refused.
- Per session (Edit → Jump hosts…): agent forwarding, zlib compression, keepalive.

## Tunnels (port forwarding)

Edit an SSH session → **Port forwarding**: add *Local* (`-L`), *Remote* (`-R`) or *Dynamic* (`-D`, a SOCKS4/4a/5 proxy) forwards. Listeners bind to 127.0.0.1 unless you enter another address. Forwards marked *Start with the session* come up when the tab connects.

The **Tunnels** window shows every forward of every open tab and of background connections, with state, open/total connections, bytes and the last error. Stop, restart or remove each; add forwards on the fly; **Save these forwards in the session**. **Connect** opens a saved session in the background (no terminal) just for its tunnels; password or OTP questions appear in a dialog.

## Remote desktops

- **RDP** sessions open in the system client: `mstsc` (Windows), Windows App / Microsoft Remote Desktop (macOS), FreeRDP 2/3 or Remmina (Linux). The password is passed to FreeRDP on stdin only, never on a command line or in the `.rdp` file (deleted after use). With other clients you type it in the client.
- **VNC** sessions open in a facterm window: RFB 3.3/3.7/3.8, no auth or VNC password, Raw/CopyRect/RRE/Hextile/ZRLE, resize, clipboard both ways, keyboard and mouse, Ctrl+Alt+Del, full screen, fit/1:1, view-only. A VNC session can go **through a saved SSH session** (an automatic local forward).
- **Web** sessions open in your browser.

## Network tools

Ping, traceroute, DNS lookup (A, AAAA, MX, NS, TXT, CNAME, SOA, SRV, CAA, PTR; system or chosen server), reverse DNS, whois (with referrals), TCP port test, TLS (protocol, cipher, full chain, expiry, SANs, fingerprints, verification verdict), HTTP analysis (redirect chain, headers, HSTS), path MTU, interfaces, routing table, ARP/NDP and a subnet calculator. One target per run; nothing scans networks. Output streams live and exports as text or JSON. Ping, traceroute and MTU use the system commands (never through a shell; host names are validated).

## Monitoring

Add saved SSH sessions; every *n* seconds facterm runs **one read-only command** (`/proc`, `df`, `ps`, or `sysctl`/`vm_stat` on macOS/FreeBSD) — nothing is installed. The dashboard shows CPU (with a sparkline), memory, swap, load, fullest disk, network rates and uptime; click a server for disks, top processes and alerts. Thresholds (warning/critical) raise one notice per change, with hysteresis. Export each server's history as CSV.

## Snippets and automation

A snippet library with folders, search and variables: `{{name}}`, `{{name|default}}`, plus `{{host}}`, `{{user}}`, `{{session}}`, `{{date}}` per target. Each snippet is rated *safe*, *caution* or *dangerous* (`rm -rf`, `reload`, `write erase`, `mkfs`…); anything not safe shows the rendered commands and needs an explicit confirmation. Run on several sessions sequentially or in parallel (concurrency limit), optionally stopping at the first error. Results group identical outputs to spot the odd one out. Runs are kept in a history with outputs redacted, and recorded in the audit log.

## Configuration backups

Add devices (a saved SSH session + a device type: Cisco IOS/NX-OS/ASA, Arista EOS, Junos, RouterOS, FortiOS, ProCurve, Huawei VRP, or your own profile with explicit commands). **Back up all now** or set an interval (runs while facterm is open). A new version is stored only when the configuration changed after removing volatile lines (timestamps, NTP drift, re-salted secrets). Compare any two versions, search all configurations (text or `/regex/`), export a version, export a CSV report. Files live in `<data folder>/config-backups/`.

## Security center

Status of secret storage (system keychain or encrypted file), host-key policy, known hosts, agent connector, OSC 52. **App lock**: a password (PBKDF2-SHA256, never stored in clear), lock now or after *n* idle minutes; sessions and tunnels keep running while locked. **Audit log** (`audit.log`, 0600, redacted): imports, exports, tunnels, automation runs, lock events.

**Encrypted backup** (Settings → Import → Export): sessions, and optionally passwords, sealed with ChaCha20-Poly1305 under a PBKDF2 key (600 000 rounds) from a passphrase of at least 10 characters. Restore merges into the library (existing sessions are kept).
