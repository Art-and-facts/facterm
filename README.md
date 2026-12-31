<div align="center">

<img src="crates/facterm/assets/icon-256.png" alt="facterm icon" width="128" height="128">

# facterm

**A fast, native terminal and remote-access toolkit for network and infrastructure engineers.**

SSH · SFTP · Telnet · Serial · RDP · VNC · Tunnels · Network tools · Monitoring · Automation

[![CI](https://github.com/Art-and-facts/facterm/actions/workflows/rust.yml/badge.svg)](https://github.com/Art-and-facts/facterm/actions/workflows/rust.yml)
[![Release](https://img.shields.io/github/v/release/Art-and-facts/facterm?display_name=tag&sort=semver)](https://github.com/Art-and-facts/facterm/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-lightgrey.svg)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)

[Download](https://github.com/Art-and-facts/facterm/releases/latest) ·
[User guide](docs/GUIDE.md) ·
[Changelog](CHANGELOG.md) ·
[Report a bug](https://github.com/Art-and-facts/facterm/issues/new) ·
[Contribute](#contributing)

</div>

---

facterm puts everything you open a dozen tools for into one window: terminals with tabs and splits, saved sessions with jump hosts, file transfer, remote desktops, SSH tunnels, network diagnostics, server monitoring and multi-host automation. It is written in Rust (egui + alacritty_terminal) and runs the same on macOS, Windows and Linux, with no Electron, Node or OpenSSL inside.

## Highlights

- **Every protocol you need:** SSH (password, keys, agent, OTP, multiple jump hosts, proxies), SFTP explorer, Telnet, serial consoles, a TFTP server, RDP, a built-in VNC viewer and web sessions.
- **SSH tunnels:** local, remote and dynamic (SOCKS4/5) forwards, started with a session or on their own, all visible in one Tunnels window.
- **Bring your sessions with you:** import from MobaXterm, Remmina, Royal TS / TSX and `~/.ssh/config`, with a preview, duplicate detection and a report.
- **Network toolkit:** ping, traceroute, DNS, whois, TCP, TLS certificate inspection, HTTP analysis, MTU, routes, ARP/NDP and a subnet calculator.
- **Agentless monitoring:** CPU, memory, disks, network and alerts for your servers over plain SSH; nothing to install on them.
- **Automation:** a snippet library with variables, multi-host runs, output comparison and a confirmation step for dangerous commands.
- **Configuration backups** for Cisco, Arista, Juniper, MikroTik, Fortinet and more, with versions and diffs.
- **Security first:** host keys checked before any password is sent, passwords protected by the system keychain, app lock, audit log and encrypted exports.
- **AI, on your terms:** an optional assistant (bring your own key, or a local model) and an MCP connector that lets agents use only the workspaces you share.

## Install

Download the package for your system from the [latest release](https://github.com/Art-and-facts/facterm/releases/latest):

| System | File |
|---|---|
| macOS (Apple silicon / Intel) | `facterm_<version>_aarch64.dmg` / `facterm_<version>_x64.dmg` |
| Windows | `facterm_<version>_x64-setup.exe` (installs for the current user) |
| Debian / Ubuntu | `facterm_<version>_amd64.deb` |
| Fedora / RHEL / openSUSE | `facterm-<version>-1.x86_64.rpm` |
| Other Linux | `facterm_<version>_x86_64.AppImage` |

<details>
<summary><b>macOS says facterm "is damaged" or "can't be opened"?</b></summary>

Release builds are not notarized by Apple yet. After moving facterm to Applications, either right-click it → **Open** → **Open**, or run:

```sh
xattr -dr com.apple.quarantine /Applications/facterm.app
```

- **macOS:** right-click facterm in Applications → **Open** → **Open** (or System Settings → Privacy & Security → **Open Anyway**). If macOS says facterm "is damaged", run `xattr -dr com.apple.quarantine /Applications/facterm.app`.
- **Windows:** in the SmartScreen dialog choose **More info** → **Run anyway**.

<details>
<summary><b>Build from source</b></summary>

You need Rust 1.100 or newer (pinned in `rust-toolchain.toml`). On Linux, also install the system packages listed in `.github/workflows/rust.yml`.

```sh
cargo run --release -p facterm     # run the app
cargo test --workspace             # run the tests
```
</details>

## How it works

1. **Add your hosts.** Press `Cmd+N` / `Ctrl+Shift+N` for a new session, type `user@host` in the Hosts search or the command palette to connect right away, or import your existing sessions (rail → **Import**).
2. **Connect.** Double-click a host. Sessions open in tabs; split them right or down, drag them around, and group them into workspaces that you can switch without disconnecting anything.
3. **Work across hosts.** Turn on **MultiExec** to type into every pane at once, or run a saved snippet on many hosts and compare the outputs.
4. **Use the tools.** The icon rail on the left opens Files (SFTP), TFTP, Tunnels, Network tools, Monitoring, Snippets, Configuration backups, Import, the Security center, the AI assistant and Settings. Everything is also in the command palette (`Cmd+K` / `Ctrl+Shift+P`).

New here? A fresh install comes with **simulated devices** (a Linux server and a Cisco switch) that run inside facterm and never touch the network, so you can try everything safely.

The [user guide](docs/GUIDE.md) walks through each tool in detail.

## Features

<details>
<summary><b>Terminals and sessions</b></summary>

- Hosts screen with cards or a list, folders, colour tags, live status and full keyboard navigation.
- Sessions sidebar with filtering and drag and drop into tabs or splits.
- Tabs, splits you rearrange by dragging, maximize, workspaces and a command palette.
- An overview of every tab with live pictures, reopen closed tab, tab names and colours.
- Notifications for sessions that drop, transfers that finish and bells in tabs you are not looking at.
- Clickable links, find with marks on the scrollbar, jumps between prompts, and a question before a multi-line paste runs on a device.
- Session logs (global or per session, file-name templates, optional timestamps).
- Highlighting overlay for IPs, MACs, errors, interface states and your own regex rules; the terminal bytes are never changed.
- Light and dark themes with three neutral tints and five accents, 14 terminal colour schemes, and an adjustable interface size.
</details>

<details>
<summary><b>Protocols</b></summary>

- **SSH:** password, key file, SSH agent, keyboard-interactive (OTP), several jump hosts, SOCKS4/5 / HTTP CONNECT / local proxy command, keepalive, agent forwarding, compression, legacy algorithms for old devices.
- **Host keys:** *Ask* (default) shows the fingerprint before any credential is sent; *Trust on first use* and *Strict* are available; a changed key is always refused.
- **SFTP explorer** on the same connection: browse, upload by drag and drop, download, rename, delete, "cd here".
- **Telnet** with line-ending choice; **serial consoles** with full line settings and BREAK; a **TFTP server** for configs and firmware.
- **RDP** through the system client, **VNC** in a built-in viewer (optionally through an SSH tunnel), and **web** sessions.
</details>

<details>
<summary><b>Tunnels, network tools and monitoring</b></summary>

- Local (`-L`), remote (`-R`) and dynamic SOCKS (`-D`) forwards per session, auto-started or on demand, with live traffic and errors.
- Background SSH connections just for tunnels, with password and OTP prompts.
- Network tools that run one target at a time and never scan networks; results export as text or JSON.
- Agentless monitoring dashboard with thresholds, alerts, history and CSV export.
</details>

<details>
<summary><b>Automation and backups</b></summary>

- Snippet library with folders, search and variables (`{{name}}`, `{{host}}`, `{{date}}`…).
- Risk rating for every snippet; anything not safe shows the exact commands and needs confirmation.
- Sequential or parallel runs with a concurrency limit, stop on first error, and grouped outputs.
- Configuration backups with vendor profiles, change detection (volatile lines ignored), versions, diff, search and reports.
</details>

<details>
<summary><b>Security and privacy</b></summary>

- Passwords and API keys are never stored in plain text; they are protected by the system keychain (an encrypted file is used where no keychain exists).
- Imported `ProxyCommand` lines are never executed.
- App lock, redacted audit log and passphrase-encrypted export / restore of sessions and passwords.
- AI requests are redacted (public IPs, passwords, keys, SNMP communities) before leaving your computer.
</details>

<details>
<summary><b>AI agents (MCP)</b></summary>

facterm can let agents such as Claude Code or Cursor read and drive your terminals, **only in the workspaces you share**. Choose a level per workspace (Off, Read-only, Approve each command, Full control), then turn on **Settings → Agent connector** and copy the setup for your agent, for example:

```sh
claude mcp add facterm -- /Applications/facterm.app/Contents/MacOS/facterm mcp
```

The connector listens on 127.0.0.1 behind a token, output is redacted, every call is listed in **Agent activity**, and **Disconnect agents** stops everything at once.
</details>

## Keyboard shortcuts

macOS uses `Cmd`. Windows and Linux use `Ctrl+Shift`, so plain `Ctrl+letter` stays with your shell.

| Action | macOS | Windows / Linux |
|---|---|---|
| Command palette | `Cmd+K` | `Ctrl+Shift+P` |
| All tabs / notifications | `Cmd+Shift+O` / `Cmd+Shift+I` | `Ctrl+Shift+O` / `Ctrl+Shift+J` |
| New session / local terminal | `Cmd+N` / `Cmd+T` | `Ctrl+Shift+N` / `Ctrl+Shift+T` |
| Quick connect | `Cmd+L` | `Ctrl+Shift+L` |
| Split right / down | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Close pane / tab | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Shift+Q` |
| Reopen closed tab | `Cmd+Shift+T` | `Ctrl+Alt+Shift+T` |
| Switch tab | `Ctrl+Tab`, `Cmd+1…9` | `Ctrl+Tab`, `Alt+1…9` |
| MultiExec | `Cmd+Shift+M` | `Ctrl+Shift+M` |
| AI assistant | `Cmd+I` | `Ctrl+Shift+I` |
| Sidebar / explorer | `Cmd+B` / `Cmd+E` | `Ctrl+Shift+S` / `Ctrl+Shift+B` |
| Find / clear | `Cmd+F` / `Cmd+Shift+K` | `Ctrl+Shift+F` / `Ctrl+Shift+K` |
| Previous / next prompt | `Cmd+Shift+↑` / `Cmd+Shift+↓` | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` |
| Settings | `Cmd+,` | `Ctrl+,` |
| Reconnect | `Cmd+Shift+R` | `Ctrl+Shift+R` |

## Where your data lives

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/facterm` |
| Windows | `%APPDATA%\facterm\config` |
| Linux | `~/.config/facterm` |

Sessions, workspaces, settings, known hosts, snippets, backups and the audit log are plain files in that folder. Session logs go to `Documents/facterm logs` unless you choose another folder.

## Contributing

**Issues and pull requests are very welcome!** facterm is a young project and real-world feedback is what makes it better.

- 🐛 **Found a bug?** [Open an issue](https://github.com/Art-and-facts/facterm/issues/new) with your OS, the facterm version and the steps to reproduce. Screenshots and logs help a lot (please remove any passwords or private addresses).
- 💡 **Missing a feature or a device type?** Open an issue describing your use case; ideas for importers, vendor profiles and network tools are especially welcome.
- 🔧 **Want to fix something?** Fork the repo, create a branch and open a pull request. Before submitting, please run:

  ```sh
  cargo fmt --all
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  ```

  Keep pull requests focused, add tests for new behaviour, and never commit real credentials or customer data in fixtures.
- 🔒 **Security issue?** Please don't open a public issue; use [GitHub's private vulnerability reporting](https://github.com/Art-and-facts/facterm/security/advisories/new) instead.

### Project layout

```
crates/
  facterm             the app (egui UI)
  facterm-core        sessions, secrets, importers, monitoring, snippets, backups, audit log
  facterm-term        terminal model and view (alacritty_terminal)
  facterm-transports  local PTY, SSH/SFTP (russh), tunnels, Telnet, serial, proxies, simulators
  facterm-net         network toolkit (DNS, TLS, HTTP, whois, ping, routes…)
  facterm-rdesk       VNC client and RDP launcher
  facterm-tftp        TFTP server
  facterm-mcp         agent connector (MCP)
```

The app icon's source is `crates/facterm/assets/icon.svg`; run `python3 crates/facterm/assets/make_icons.py` on macOS 14 or later to regenerate the PNG, `.ico` and `.icns` files.

## License

[MIT](LICENSE). facterm is an independent project and contains no code or artwork from the tools it imports from. Its interface follows the design of [Tern](https://github.com/stencil-hq/tern) (MIT) by Stencil Labs, without its code.
