# facterm: Rust rewrite design

Status: approved by owner · 2026-11-27

## Intent

facterm is being rewritten from Electron/React/TypeScript into a single native Rust application. The goal is a cross-platform "Swiss army knife for networking": an alternative to MobaXterm for network and infrastructure engineers that runs the same on macOS, Linux and Windows.

The owner uses MobaXterm daily for:
- SSH
- Telnet
- Serial consoles
- The TFTP server
- MultiExec

They also want AI agents to be able to work inside facterm, limited to the workspaces they choose to share.

### Why Rust and why native

- Everything in Rust, with no web view, as the owner chose.
- One small, fast binary per platform.
- No dependency on Chromium or WebKitGTK.

### Success

- An engineer on any of the three OSes can do all of the following without MobaXterm:
  - Open SSH, Telnet and serial sessions to network gear.
  - Push a config or firmware with the built-in TFTP server.
  - Type into many devices at once.
  - Import their existing MobaXterm sessions.
- An AI agent connected over MCP can read and drive only the shared workspaces, within each workspace's permission level.

## Goals (v1)

1. **Parity with the current Electron app.** Every behavior in `2026-11-27-electron-baseline-spec.md` §1–9, with the bugs in §10 fixed rather than ported. This covers:
   - Sessions sidebar: folders, search, colour tags, drag and drop.
   - Tabs and splits.
   - SSH with SFTP explorer and transfers.
   - Local shell.
   - Simulated Linux and Cisco sessions.
   - Command palette and shortcuts.
   - AI chat panel (BYO key: Anthropic, OpenAI, Gemini, local OpenAI-compatible) with redaction.
   - Device Quick scan.
   - Light and dark themes.
   - Persistent layout.
2. **Telnet sessions.**
   - RFC 854 client with option negotiation: ECHO, SGA, NAWS (window size), TTYPE, BINARY.
   - Configurable port.
   - Keepalive (NOP).
   - "Return sends CR/LF vs CR NUL".
3. **Serial sessions.**
   - Port picker that enumerates available ports. A "choose at connect" option asks for the port each time.
   - Baud 1200–921600 plus a custom value; data bits 5–8; stop bits 1/2; parity N/O/E/M/S; flow control none, XON/XOFF, RTS/CTS.
   - Send BREAK (needed for password recovery on Cisco and others).
   - Survives the USB adapter being unplugged: the pane shows "disconnected" and pressing Enter reconnects.
4. **TFTP server.**
   - Toolbar/tools window: start/stop, root folder, bind address and port.
   - Read and write, with options blksize/tsize/timeout/windowsize (RFC 2347/2348/2349/7440).
   - Per-transfer log with progress.
   - "Allow writes" toggle, off by default. Path traversal is refused.
   - Port 69 needs elevated rights on macOS and Linux. The UI says so clearly and offers an alternative port. A failure to bind is never silent.
5. **MultiExec.**
   - A toggle that sends keystrokes typed in one pane to a chosen set of panes in the current workspace.
   - Every included pane is visibly marked. One click excludes a pane.
   - Paste counts as input.
6. **SSH additions beyond the baseline:**
   - Jump hosts (one or more hops).
   - Keepalive.
   - SSH agent on all three OSes: Unix socket on macOS and Linux; Pageant and the OpenSSH named pipe on Windows.
   - `~` expansion in key paths.
   - Known-hosts management UI.
7. **Session logging to file**, per session or global. Filename template supports session name, host and date. Optional timestamps.
8. **Keyword highlighting.** The baseline highlighter, plus a Cisco/network scheme and user-defined regex rules.
9. **MobaXterm import** of `.mxtsessions` and `MobaXterm.ini` (see `2026-11-27-mobaxterm-reference.md`):
   - SSH, Telnet and Serial sessions with their folders.
   - Other types are kept as disabled placeholders.
   - Passwords are not imported.
10. **Import of existing facterm/netpet Electron data** (`netpet-config.json`): sessions, settings, AI keys. The UI and workspace state stored in localStorage is not migrated.
11. **Workspaces.**
    - A workspace is a named set of tabs (with their splits).
    - The user can create, rename, switch and close workspaces. All of them are restored on launch.
    - Each workspace has an **agent access level**.
12. **Agent connector (MCP).** See its section below.

## Non-goals (v1, possibly later)

- SSH tunnel manager
- Macros with wait-for-pattern
- Network and port scanner
- Wake-on-LAN
- Other built-in servers (FTP, HTTP, SSH, iperf)
- RDP, VNC, Mosh, X11 server and forwarding
- Detachable tabs
- Remote monitoring bar
- Credential manager with master password beyond what is listed under storage
- Auto-update

## Anti-goals (failure even if it "works")

- Any path by which an agent, MultiExec or AI insert sends bytes to a device without the user's chosen control level. Examples: a workspace marked read-only can still be typed into, or approval can be bypassed.
- A feature that silently doesn't work on one OS. If something is platform-limited, the UI says so.
- Copying MobaXterm code, icons or artwork.
- Secrets in plain text on disk when the OS offers a keychain.

## Constraints

- **Platforms:**
  - macOS 12+ on arm64 and x86_64.
  - Windows 10 1809+ (ConPTY) on x86_64.
  - Linux x86_64, X11 and Wayland.
- CI builds and tests on all three. No release goes out unless all three are green.
- **No OpenSSL dependency.** Use rustls and pure-Rust crypto, so Windows and Linux builds need no system libraries beyond the GUI and udev basics.
- The repository stays `facterm`. The Electron code is removed once the Rust app reaches parity. Until then they sit side by side.

## Approaches considered

| Approach | Trade-off | Decision |
|---|---|---|
| **Pure Rust: egui/eframe UI + `alacritty_terminal` terminal engine** | Everything in Rust, one binary, fast, no web view. Terminal rendering, explorer and dialogs must be written by hand. | **Chosen by owner** |
| Tauri (Rust backend, keep React + xterm.js) | Fastest path, proven terminal. Not "everything in Rust", and Linux depends on WebKitGTK quirks. | Rejected |
| iced or Slint instead of egui | Retained-mode and nicer theming. Smaller ecosystem for custom widgets like a terminal grid, and slower iteration. | Rejected in favour of egui |

**Agent control (owner's choice):** per shared workspace, an access level of Off / Read-only / Approve each command / Full control.

## Architecture

### Cargo workspace layout

| Crate | Role |
|---|---|
| `facterm-core` | Data model, storage, import, sessions as an abstract `Transport` (bytes in/out, resize, close, state). Redaction. Highlight rules. Device parsers. No UI. |
| `facterm-transports` | SSH (`russh`, `russh-sftp`), Telnet (own), Serial (`serialport`), Local (`portable-pty`), Sim (port of `src/main/sim`) |
| `facterm-term` | `alacritty_terminal` wrapper and the egui terminal widget: rendering, selection, scrollback, find, mouse, IME, highlighting overlay |
| `facterm-tftp` | TFTP server library |
| `facterm-mcp` | MCP server (`rmcp`) and the access-control gate |
| `facterm` (app) | eframe UI and the `facterm mcp` stdio subcommand |

### Runtime

- A tokio runtime runs on background threads. Each pane owns a session task.
- The UI talks to session tasks over channels and requests repaints when output arrives.
- The terminal grid lives behind a mutex shared by the session task, which feeds the parser, and the UI, which renders.

### Storage

- Location: the `directories` crate, under app name `facterm`.
- Non-secret data (`sessions.json`, `settings.json`, `workspaces.json`, `known_hosts`) is JSON. Each file has a `version` field and is written atomically (temp file, then rename).
- Secrets go in the OS keychain via the `keyring` crate. This covers session passwords, passphrases and AI keys.
- If no keychain is available (for example Linux without a Secret Service), secrets fall back to a local file encrypted with a key that is itself stored in a local file. The UI says that this is weaker.

### Fonts and theme

- JetBrains Mono and IBM Plex Sans (both OFL) are embedded.
- Light and dark themes follow the baseline palette. "System" follows the OS and reacts when it changes.

## Agent connector (MCP)

### Process model

- The GUI app runs an MCP server on `127.0.0.1` (Streamable HTTP). It requires a bearer token, generated on first run and shown in Settings → Agent connector.
- `facterm mcp` is a stdio shim. Agents that launch MCP servers as subprocesses (Claude Code, Cursor, …) run it, and it forwards to the running app. If the app isn't running, the shim returns a clear error.
- Settings shows copy-paste config snippets for common agents.

### Visibility and access

- An agent sees only workspaces whose access level is not Off. New workspaces default to **Off**.
- Each workspace has one of these levels:

| Level | What the agent can do |
|---|---|
| Read-only | List sessions and panes; read screen and scrollback (redacted by the same redaction as the AI panel, with a per-workspace toggle to send raw); wait for output patterns. It cannot send input. |
| Approve each command | As Read-only, plus `send_input`/`run_command` requests. Each request appears in the target pane as a banner showing the exact text, with Allow / Deny (and "Allow all for N minutes"). Nothing is sent until Allow. Requests time out after a configurable time; the default is 5 minutes. |
| Full control | Input is sent immediately. The pane shows a persistent "agent active" marker, and every agent action is logged. |

### Tools (initial set)

- `list_workspaces`
- `list_panes`
- `read_output` (screen or last N lines of scrollback)
- `wait_for` (regex, timeout)
- `send_input` (raw text)
- `run_command` (line plus Enter, then wait for prompt or timeout)
- `open_session`: open a saved session into a shared workspace. Only allowed at Full control, or with approval.
- `tftp_status`

### Audit and kill switch

- Every agent call is recorded in an "Agent activity" log in the UI. Each entry has: time, tool, pane, text, and the decision.
- A global "Disconnect agents" kill switch sits in the status bar.

## Platform specifics the builder must handle

- **Local shell defaults:**
  - Windows: PowerShell. Choices are PowerShell 7 if installed, Windows PowerShell, cmd and WSL distros.
  - macOS: `$SHELL`, falling back to zsh.
  - Linux: `$SHELL`, falling back to `/bin/bash` then `/bin/sh`.
- **Shortcuts:** the baseline scheme (Cmd on macOS; Ctrl+Shift elsewhere), with baseline bug §10.7 fixed so no bare Ctrl+letter is taken from the shell.
- **Serial port naming:**
  - Windows `COMn`.
  - macOS: list `/dev/cu.*` before `/dev/tty.*`.
  - Linux: `/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*`. When permission is denied, explain the `dialout`/`uucp` group.
- **Packaging** via `cargo-packager` or equivalent:
  - `.dmg` (signed and notarized when credentials are provided; otherwise unsigned, documented)
  - `.msi` or NSIS `.exe`
  - `.deb`, `.rpm` and AppImage

## Testing (minimum bar)

### Unit tests

- MobaXterm parser, using fixtures, including the `_Std_Colors_0_` expansion and escapes.
- Telnet negotiation state machine.
- TFTP packet codec and option negotiation.
- Redaction (baseline §6 rules plus the §10.1 fixes).
- Highlight rules.
- Sim command behavior.
- Workspace and storage round-trip and migration from `netpet-config.json`.
- MCP access gate: every level and every tool.

### Integration tests

- SSH against an in-process `russh` server: password, key, keyboard-interactive, jump host, SFTP operations, host-key change refusal.
- TFTP read and write round-trip over loopback with each option.
- Telnet against an in-process test server.
- Serial against a virtual pair (`socat` pty pair on macOS and Linux CI; skipped with a visible notice on Windows CI).
- MCP end to end: shim → app → pane, with each access level.

### Manual check per release

- A smoke checklist run on each OS: open each session type, split, MultiExec, TFTP push, import, MCP from Claude Code.

## Delivery order (each stage runs on its own)

1. Skeleton: workspace crates, CI on 3 OSes, eframe window, terminal widget with local shell, tabs and splits, storage, themes.
2. Sessions sidebar and session dialog. Import of `netpet-config.json`. SSH (including jump hosts and agent). Known hosts. SFTP explorer and transfers.
3. Telnet, Serial, TFTP server.
4. MultiExec, logging, highlighting, command palette and full shortcuts, workspaces.
5. Sim sessions, AI panel and redaction, Quick scan.
6. MCP agent connector.
7. MobaXterm import. Packaging. Removal of the Electron code. README.

## Decisions settled after the builder check (designer's calls, owner may override)

- **Input sources.** All input reaches a pane through one router that tags each write with its source (keyboard, paste, MultiExec, AI-panel insert, agent).
  - Agent access levels govern **agent** writes only. MultiExec and AI insert are the user's own actions and are always allowed.
  - AI insert never sends a trailing newline and never runs embedded newlines; multi-line text is pasted as a bracketed paste (fixes baseline §10.4).
  - Agent input is never fanned out by MultiExec.
- **Proxies are in v1.** SSH and Telnet support SOCKS4/5, HTTP CONNECT and a local proxy command (`%host %port %user` substitution). The MobaXterm importer maps proxy and gateway fields to working settings. Anything it cannot map is listed in an import report shown to the user, never dropped silently.
- **Session ownership and hidden workspaces.**
  - Sessions are owned by the app, not the visible workspace. Switching workspaces keeps every session connected and keeps agents working.
  - Pending approval requests also appear in a global queue: a status-bar badge, a badge on the workspace switcher, and an OS notification when the window is unfocused. Requests can be approved from the queue.
  - Panes cannot move between workspaces in v1, so a pane's agent access level cannot change by moving it.
  - On launch every restored pane is idle, and pressing Enter connects it. Nothing auto-connects, especially serial.
- **Window chrome.**
  - macOS: native menu bar (with standard Edit menu, Cmd+Q, Cmd+H) via `muda` or equivalent; transparent full-size title bar with the toolbar as drag region, as in the baseline.
  - Windows and Linux: native window decorations and an in-window menu button. No native menu bar there.
- **Stages.** Each stage must build, pass CI on all three OSes, and run. The owner keeps using the Electron app until stage 7. Electron-data import moves to stage 2, so stage-2 builds already have the owner's sessions.

- **Legacy SSH (owner's choice).** Each session has an opt-in "Allow legacy algorithms" checkbox that enables what the pure-Rust stack supports (SHA-1 key exchange, `ssh-rsa` SHA-1 signatures, CBC ciphers). DSA-only devices are out of scope; the connection error says so and suggests Telnet or serial. No OpenSSL.
- **MobaXterm import is unverified (owner has no export).** Fixtures are hand-built from the decoded format. The import report says the importer is new, and lists every line it could not parse.

## Left to the builder

- Exact crate versions.
- Module layout inside crates.
- Widget-level visual details within the baseline look.
- Choice of packager.
- How the terminal renderer batches glyphs.
- Exact MCP tool argument schemas.
