# facterm

A fast, native terminal and network toolkit for network and infrastructure engineers: SSH with jump hosts and SFTP, Telnet, serial consoles, a TFTP server, MultiExec, logging, keyword highlighting and workspaces in one window. It runs the same on macOS, Windows and Linux.

It is written in Rust (egui + alacritty_terminal). There is no Electron, Node or OpenSSL inside.

## Install

Download the package for your system from the [Releases](https://github.com/wsszdev/facterm/releases) page:

| System | File |
|---|---|
| macOS (Apple silicon / Intel) | `facterm_<version>_aarch64.dmg` / `_x64.dmg` |
| Windows | `facterm_<version>_x64-setup.exe` (installs for the current user) |
| Debian / Ubuntu | `facterm_<version>_amd64.deb` |
| Fedora / RHEL / openSUSE | `facterm-<version>-1.x86_64.rpm` |
| Other Linux | `facterm_<version>_x86_64.AppImage` |

### Unsigned builds

Release builds are signed only when signing credentials are configured. If yours is unsigned:

- **macOS:** right-click facterm in Applications → **Open** → **Open** (or System Settings → Privacy & Security → **Open Anyway**). If macOS says facterm "is damaged", run `xattr -dr com.apple.quarantine /Applications/facterm.app`.
- **Windows:** in the SmartScreen dialog choose **More info** → **Run anyway**.

### Build from source

You need Rust 1.100 or newer (pinned in `rust-toolchain.toml`). On Linux you also need the system packages listed in `.github/workflows/rust.yml`.

```sh
cargo run --release -p facterm        # run
cargo test --workspace                # tests
cd crates/facterm && cargo packager --release --formats app   # macOS .app (the release workflow wraps it in a .dmg with hdiutil)
```

## Features

New in 0.3 (details in [docs/GUIDE.md](docs/GUIDE.md), changes in [CHANGELOG.md](CHANGELOG.md)): neutral graphite theme, session import from MobaXterm / Remmina / Royal TS / OpenSSH with preview, SSH tunnels (local, remote, SOCKS), RDP / VNC / web sessions, network tools, agentless monitoring, snippets and multi-host automation, configuration backups with diff, and a security center (host-key policy, app lock, audit log, encrypted export).

- **Hosts screen** (the house at the left of the tabs, or the first icon of the rail):
  - your saved sessions as cards grouped by folder, or as a list (the default from 60 hosts);
  - search that doubles as quick connect: type `user@host[:port]` and press Enter;
  - keyboard: `/` to search, arrows, Enter to connect, F2 to edit, Delete or ⌫ to delete, `Cmd+↑` / `Ctrl+↑` for the parent folder, Escape clears the search then returns to the grid.
- **Icon rail:** Hosts, Files (SFTP), TFTP, AI assistant, Agent activity and Settings.
- **Sessions sidebar** beside the terminals; hide or show it with the sidebar button next to Home, the button in its header, or `Cmd+B` / `Ctrl+Shift+S`:
  - nested folders, filter, drag and drop into tabs or splits, colour tags, live status dots;
  - full keyboard navigation (arrows, Enter, F2, Delete, `/` to filter).
- **SSH:**
  - password, key file (with `~`) or SSH agent;
  - keyboard-interactive (OTP) answered in the terminal;
  - several jump hosts per session;
  - SOCKS4/5, HTTP CONNECT or a local proxy command (`%host %port %user`);
  - keepalive;
  - "Allow legacy algorithms" for old devices;
  - host keys are trusted on first use, a changed key is refused, and Settings has a known-hosts list.
- **SFTP explorer** on the same SSH connection: browse, upload (button or drop files), download files and folders, rename, delete, new folder, "cd here" in the terminal.
- **Telnet**, with the newline choice (CR LF / CR / LF) and keepalive.
- **Serial consoles:**
  - USB adapters are listed first;
  - speed, data bits, parity, stop bits and flow control;
  - Send BREAK (password recovery).
  - On Linux, add yourself to the `dialout` (Debian/Ubuntu) or `uucp` (Arch) group if the port is refused.
- **TFTP server** for pushing configs and firmware, with a folder, an address, uploads on or off, and per-transfer progress.
- **Tabs and splits:** split right or down, maximize a pane, drag tabs, and a tab menu (duplicate, reconnect, close others / to the right).
- **MultiExec:** type into every pane of the workspace at once. Each pane shows an orange frame and a MULTI chip; click the chip to exclude that pane.
- **Session logs:** plain-text logs, global or per session, a file-name template (`{session} {host} {date} {time}`) and optional UTC timestamps.
- **Highlighting:** IPs, MACs, errors and states, a Cisco/network scheme (interfaces, up/down, permit/deny, syslog severities), and your own regex rules. It is only an overlay: the terminal bytes are never changed.
- **Workspaces:** named sets of tabs. Switching never disconnects anything.
- **Command palette** (`Cmd+P` / `Ctrl+Shift+P`): sessions, open tabs, workspaces and every command.
- **Simulated devices** (`SIM`): a Linux server and a Cisco IOS switch/router that run inside facterm and never touch the network. Use them to practise or demo; four are added on a fresh install. The Linux sim has its own filesystem in the explorer.
- **AI assistant** (bring your own key: Anthropic, OpenAI, Gemini, or a local OpenAI-compatible server such as Ollama):
  - ask about the session;
  - Insert puts a command on the prompt without running it;
  - Run asks first;
  - **Quick scan** (offline) and **Analyze** turn `show` output into an interface/neighbour summary.
  - Terminal text is redacted before it leaves your computer (public IPs, passwords, secrets, keys, SNMP communities). Only the last 400 lines are sent.
- **AI agents over MCP:** see below.
- **Import:** the previous facterm (Electron) app (Settings → Import), and MobaXterm, Remmina, Royal TS / TSX and OpenSSH through the import wizard — see [docs/GUIDE.md](docs/GUIDE.md#importing-sessions).

## AI agents (MCP)

facterm can let AI agents such as Claude Code or Cursor read and drive your terminals, **only in the workspaces you share**:

1. Open the workspace menu (left of the tabs) → **Agent access**, and choose a level:

   | Level | What the agent can do |
   |---|---|
   | Off (default) | Nothing; it cannot even see the workspace. |
   | Read-only | List panes, read output, wait for output. |
   | Approve each command | As Read-only, plus typing, but every request waits for **Allow / Deny** in the pane. |
   | Full control | Types immediately. The panes show an **AGENT** chip. |

2. Turn on **Settings → Agent connector** and copy the setup for your agent, e.g. for Claude Code:

   ```sh
   claude mcp add facterm -- /Applications/facterm.app/Contents/MacOS/facterm mcp
   ```

   On Windows, agents run the console helper `facterm-mcp.exe` installed next to `facterm.exe`; the snippets in Settings already point at it.

How it is kept safe:

- **Local only:** the connector listens on 127.0.0.1, behind a token.
- **Redaction:** output is redacted like the AI panel unless you allow raw output for that workspace.
- **Audit:** every agent call is listed in **Agent activity**.
- **Kill switch:** **Disconnect agents** in the status bar stops everything at once.
- **Approval timeout:** requests not answered in time (5 minutes by default) are refused.

## Shortcuts

macOS uses `Cmd`. Windows and Linux use `Ctrl+Shift`, so bare `Ctrl+letter` stays with your shell.

| | macOS | Windows / Linux |
|---|---|---|
| Palette | `Cmd+P` | `Ctrl+Shift+P` |
| New session / local terminal | `Cmd+N` / `Cmd+T` | `Ctrl+Shift+N` / `Ctrl+Shift+T` |
| Quick connect (Hosts search) | `Cmd+L` | `Ctrl+Shift+L` |
| Split right / down | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Close pane / tab | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Shift+Q` |
| Switch tab | `Ctrl+Tab`, `Cmd+1…9` | `Ctrl+Tab`, `Alt+1…9` |
| Switch workspace | `Cmd+Ctrl+1…9` | `Ctrl+Alt+Shift+1…9` |
| Focus pane | `Cmd+Alt+Arrows` | `Ctrl+Alt+Arrows` |
| MultiExec | `Cmd+Shift+M` | `Ctrl+Shift+M` |
| AI assistant | `Cmd+I` | `Ctrl+Shift+I` |
| Sidebar / explorer | `Cmd+B` / `Cmd+E` | `Ctrl+Shift+S` / `Ctrl+Shift+B` |
| Find / clear | `Cmd+F` / `Cmd+K` | `Ctrl+Shift+F` / `Ctrl+Shift+K` |
| Reconnect | `Cmd+Shift+R` | `Ctrl+Shift+R` |

## Where your data lives

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/facterm` |
| Windows | `%APPDATA%\facterm\config` |
| Linux | `~/.config/facterm` |

- **Files there:**
  - `sessions.json`, `workspaces.json` and `settings.json`;
  - `known_hosts.json`, `snippets.json`, `snippet-runs.json`, `confbackup.json`, `audit.log`;
  - `config-backups/` (versioned device configurations);
  - `agent-token`, plus `agent-endpoint.json` while the agent connector runs.
- **Passwords and AI keys** are in the system keychain (macOS Keychain, Windows Credential Manager, Secret Service on Linux). Where no keychain exists they go to an encrypted file in the same folder, and Settings says so.
- **Session logs** go to `Documents/facterm logs` unless you choose another folder.

## Project layout

```
crates/
  facterm-core        profiles, library, secrets, importers (Electron, MobaXterm, Remmina,
                      Royal TS, OpenSSH), monitoring, snippets, config backups, backup
                      encryption, audit log, redaction,
                      parsers, AI request building, highlighting, logging, workspaces
  facterm-term        terminal model and egui view (alacritty_terminal)
  facterm-transports  local PTY, SSH/SFTP (russh), Telnet, serial, proxies, sims
  facterm-tftp        TFTP server
  facterm-net         network toolkit backend (DNS, TLS, HTTP, whois, ping, routes…)
  facterm-rdesk       VNC client (RFB) and RDP client launcher
  facterm-mcp         agent connector: access gate, MCP server, stdio shim
  facterm             the app (egui UI)
docs/superpowers/     design spec, baseline spec of the Electron app, stage plans
```

The app icon's source is `crates/facterm/assets/icon.svg`. After changing it, run `python3 crates/facterm/assets/make_icons.py` on macOS 14 or later. It regenerates the PNG, `.ico` and `.icns` files the packages and the window use.

## License

MIT. facterm contains no MobaXterm code or artwork.
