# Changelog

## 0.4.0 (2026-12-31)

### Added
- New look inspired by [Tern](https://github.com/stencil-hq/tern): terminals and pages are cards on one calm ground, the pane with the keyboard is marked by an accent line, inactive panes fade slightly. Accent colours: Teal (default), Green, Amber, Rose, Neutral.
- Terminal colour schemes (14 of them), chosen separately for the light and the dark interface.
- Command palette with categories, recent sessions, matched letters, shortcuts and direct connection to a typed address.
- All tabs: an overview of every tab of every workspace with live pictures of the terminals (`Cmd+Shift+O` / `Ctrl+Shift+O`).
- Notifications for what happens out of sight (lost sessions, transfers, bells, alerts), with a list behind the bell button, and marks on tabs with new output.
- Reopen closed tab, rename tab, tab colours.
- Move panes by dragging their header, trade two panes' places, or drop one on the tab strip to make it a tab.
- Terminal: links open with `Cmd`/`Ctrl`+click, a scrollbar with find marks, a "back to bottom" button that counts new lines, jumps between command prompts, cursor shapes, copy on select.
- A question before pasting several lines, or hidden control characters, into a program that would run them at once.
- Hosts screen: quick start tiles (keys 1 to 6) and recent hosts.
- Settings: search, a list of every keyboard shortcut, Reduce motion.
- Screen readers can name the buttons, tabs and rows facterm draws itself.

### Changed
- Terminals follow the light theme. For a dark terminal in a light window, pick a scheme in Settings → Appearance.
- macOS: `Cmd+K` opens the command palette (`Cmd+P` still does) and `Cmd+Shift+K` clears the terminal. `Cmd+,` (`Ctrl+,` elsewhere) opens the settings.
- The terminal cursor is a bar in the accent colour unless the program chooses one; Settings → Terminal brings the block back.
- Messages that used to pile up in a bar above the terminals are notifications now.
- macOS builds carry an ad-hoc signature, so a downloaded app should ask for confirmation instead of being reported as "damaged". They are still not notarized by Apple.

### Fixed
- Dragging a tab to reorder it works again.
- The interface size and terminal font size apply when their slider is let go. The interface size used to jump about and stutter under the pointer.
- Keys typed while a question is on screen no longer reach the device behind it.
- Side panels leave room for the terminal in a narrow window; the sidebar makes way first.
- Agent connector: a request with a wrong token gets its "401" answer on Windows instead of a reset connection.

## 0.3.0 (2026-12-07)

### Added
- Neutral design system: Graphite, Stone and Carbon tints, light/dark/system, interface size; no blue accent (enforced by a test).
- Session types RDP (system client), VNC (built-in viewer, optional SSH tunnel) and Web; session notes and favourites in the model.
- Session importer framework (`SessionImporter`: detect, parse, validate, preview, import, report) with MobaXterm, Remmina, Royal TS / TSX and OpenSSH importers, duplicate detection, merge strategies, secret handling and a preview wizard.
- SSH port forwarding: local, remote, dynamic SOCKS4/4a/5; auto-start per session; Tunnels window; background (headless) SSH connections with auth prompts.
- SSH agent forwarding, compression, `ServerAliveCountMax`.
- Host-key policy: Ask (default, before any credential is sent), trust on first use, strict.
- Network tools: ping, traceroute, DNS, reverse DNS, whois, TCP, TLS/X.509, HTTP, MTU, interfaces, routes, ARP/NDP, subnet calculator (`facterm-net`).
- Agentless monitoring dashboard with thresholds, alerts, history and CSV export.
- Snippets and automation: variables, risk assessment with confirmation, sequential/parallel runs, output comparison, redacted run history.
- Configuration backups with vendor profiles, change detection, versions, diff, search, report and interval runs.
- Security center: app lock, audit log, encrypted export/restore of sessions and passwords.

### Changed
- MobaXterm import now goes through the wizard (RDP/VNC/Browser sessions become real sessions; passwords are reported as encrypted).
- Terminal selection colour is neutral grey.
