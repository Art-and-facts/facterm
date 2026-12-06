# Changelog

## 0.3.0 (unreleased)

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
