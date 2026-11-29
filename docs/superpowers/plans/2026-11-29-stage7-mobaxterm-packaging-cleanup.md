# Stage 7: MobaXterm import, packaging, Electron removal, README Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** The owner can:
- import their MobaXterm sessions;
- install facterm from a native package on macOS, Windows and Linux;
- read a README that covers everything.

The Electron code is gone.

**Architecture:**
- **`facterm-core::import::mobaxterm`**: a pure parser from INI text to an `ImportReport`, mapping to existing profiles. Unsupported types become a new `SessionKind::Unsupported` placeholder that lists and keeps its fields but cannot connect.
- **Packaging:**
  - `cargo-packager` metadata in `crates/facterm/Cargo.toml` builds the `.dmg`, NSIS `.exe`, `.deb` and AppImage;
  - `cargo-generate-rpm` builds the `.rpm`;
  - a `release.yml` workflow builds them on a `v*` tag, signing on macOS only when the secrets exist.

**Tech Stack:** `cargo-packager` (CLI in CI) and `cargo-generate-rpm` (CLI in CI). No new runtime dependencies.

**Spec:** `docs/superpowers/specs/2026-11-27-facterm-rust-rewrite-design.md`:
- Goal 9 (MobaXterm import);
- "Proxies are in v1" (importer maps proxy and gateway fields; anything unmapped goes in the report);
- "MobaXterm import is unverified";
- Packaging;
- Stage 7.

The format is in `docs/superpowers/specs/2026-11-27-mobaxterm-reference.md`.

## Global Constraints

- **Passwords are never imported.**
- **The import report:**
  - always starts with "The MobaXterm importer is new: check the imported sessions.";
  - lists every line it could not parse (with its line number) and every field it could not map;
  - never drops anything silently.
- **Imported sessions** go under a top folder "MobaXterm", keeping the MobaXterm folder tree (`\` → `/`).
- **Re-import** skips a session whose name, folder and connection fields equal an existing profile, and the report counts those skips.
- **Type mapping:**

  | MobaXterm type | facterm |
  |---|---|
  | SSH (0) and SFTP (7) | SSH |
  | Telnet (1) | Telnet |
  | Serial (8) | Serial |
  | Everything else | `SessionKind::Unsupported{kind_name, host, port, username}` |

  An unsupported session shows a grey type badge, and opening it shows "This MobaXterm <kind> session cannot be opened by facterm."
- **Gateway** (SSH 8/9/10 and Telnet 6–9): becomes a jump-host SSH profile `"<gateway host>"` in the same folder (reused if an identical one exists) and is referenced in `jumps`. The gateway private key goes on that profile.
- **Proxy:** types 1/2/3/5 map to SOCKS4 / SOCKS5 / HTTP / Command. Types 4, 6 and 7 are reported as not mapped.
- **Key paths:** `_CurrentDrive_` and MobaXterm placeholders such as `_ProfileDir_` are reported, and the path is kept as written.
- **Packages:** product name "facterm", identifier `fr.facterm.app`, original icon (no MobaXterm artwork).
  - macOS `.app` / `.dmg`, minimum macOS 11;
  - Windows NSIS installer per user;
  - Linux `.deb`, `.rpm` and AppImage with a `.desktop` entry.
  - Unsigned builds are documented in the README (Gatekeeper / SmartScreen steps).
- **`facterm mcp`** must keep working from the packaged binaries, including on Windows, where the GUI subsystem is used and agents pass piped stdio.

## Review Focus

1. **A MobaXterm file with Windows line endings, a BOM, Latin-1 bytes, empty sections or a very long line.** It parses without panicking, and odd lines show up in the report. Tests: CRLF + BOM, invalid UTF-8 (lossy decoding), garbage lines.
2. **A session line with fewer fields than expected (older exports).** Missing fields take their defaults and are listed. Test: a truncated SSH line and a truncated serial line.
3. **Re-importing the same file twice.** No duplicates, and jump-host profiles are reused. Test.
4. **A `SessionKind::Unsupported` profile reaching any connect path** (open, split, reconnect, an agent's `open_session`). It gives a clear error, never a panic. Test `transport_for`.
5. **On Windows, the packaged GUI-subsystem exe run as `facterm mcp` with piped stdio.** It answers with JSON (the not-running error). The CI step does this on windows-latest.

---

### Task 1: MobaXterm parser and mapping

**Files:**
- `crates/facterm-core/src/import/mobaxterm.rs`;
- `crates/facterm-core/tests/mobaxterm.rs`;
- fixtures under `crates/facterm-core/tests/fixtures/mobaxterm/`:
  - `basic.mxtsessions` (SSH, Telnet, Serial, RDP and SFTP in nested folders, a gateway, a proxy, escapes, `_Std_Colors_0_`);
  - `crlf-bom.ini`;
  - `truncated.mxtsessions`.
- `profile.rs` gains `SessionKind::Unsupported{kind_name: String, host: String, port: u16, username: String}`.

**Produces:**
- `parse(text: &str) -> ParsedFile{sessions: Vec<RawSession{folder, name, kind: u32, conn: Vec<String>, term: Vec<String>, line: usize}>, bad_lines: Vec<(usize, String)>}`;
- `unescape(&str) -> String`;
- `expand_std_colors(Vec<String>) -> Vec<String>`;
- `import(text, existing: &Library) -> MobaImport{profiles: Vec<SessionProfile>, report: ImportReport}`, which reuses `ImportReport` from `import::mod` and adds `skipped_duplicates` and `notes: Vec<String>`.
- Serial speeds use the table and custom (> 100000 → −1000000) rule from the reference. Dsr/Dtr flow is reported and mapped to None.

- [ ] **Tests:**
  - `escapes_and_std_colors`
  - `ssh_with_gateway_proxy_and_key`
  - `telnet_and_serial_fields`
  - `unsupported_types_are_placeholders`
  - `folders_become_mobaxterm_tree`
  - `crlf_bom_and_garbage_reported`
  - `truncated_lines_use_defaults_and_are_listed`
  - `reimport_skips_duplicates_and_reuses_jumps`
  - `passwords_never_imported`
- [ ] **Commit** `feat(core): MobaXterm session import`.

### Task 2: Import in the app, and unsupported placeholders

**Files:** `library.rs` (`import_mobaxterm(path)`), `ui/settings.rs` (an "Import MobaXterm sessions…" button), the app report dialog (scrollable, Copy), `connect.rs`, `ui/sidebar.rs`, `ui/statusbar.rs`, `ui/session_dialog.rs` (Unsupported is read-only apart from name, folder and colour, like the old Sim placeholder) and `agent.rs` (`open_session` on Unsupported gives the error).

- [ ] **Tests:**
  - `transport_for_unsupported_is_clear_error`
  - `import_mobaxterm_saves_and_reports`
  - `editing_unsupported_keeps_it`
- [ ] **Commit** `feat(app): import MobaXterm sessions`.

### Task 3: Packaging and the release workflow

**Files:**
- `crates/facterm/Cargo.toml` (`[package.metadata.packager]` and `[package.metadata.generate-rpm]`);
- `crates/facterm/assets/icon.svg`, `icon.png` (512) and `icon.icns`/`.ico` generated in CI;
- `crates/facterm/assets/facterm.desktop`;
- `main.rs` gets `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`;
- `.github/workflows/release.yml`;
- `.github/workflows/rust.yml` gains a Windows step that runs `target/release/facterm.exe mcp` with piped stdio and checks the JSON error.

- [ ] **Tests:** `cargo packager --formats app` on the macOS dev machine produces a `.app` whose binary runs `mcp` and answers. CI covers the Windows piped-stdio check.
- [ ] **Commit** `build: native packages and release workflow`.

### Task 4: Remove the Electron app

**Files:** delete `src/`, `package.json`, the lockfiles, `electron-builder*`, `vite`/`tsconfig` files, `resources/`, `out/` and `build/` if Electron-only, plus every Node-related CI job and `.gitignore` entries.
- Keep `docs/` (the baseline spec stays as history).
- Keep the Electron-data importer: it reads `netpet-config.json`, not the Electron code.

- [ ] **Check:** `cargo test --workspace` passes, CI is green, and `git grep -n "electron"` finds only docs and the importer.
- [ ] **Commit** `chore: remove the Electron app`.

### Task 5: README and smoke checklist

**Files:** `README.md` (rewritten) and `docs/smoke-checklist.md`.
- **README:**
  - what facterm is;
  - install per OS (including unsigned-build steps);
  - build from source;
  - features (sessions, SSH/jump/proxy, Telnet, serial and its permissions, TFTP, MultiExec, logging, highlighting, workspaces, sims, AI panel with privacy notes, MCP agents with levels and setup snippets);
  - importing from the Electron app and MobaXterm;
  - data locations;
  - shortcuts;
  - license.
- **Smoke checklist:** the spec's per-OS run, covering each session type, split, MultiExec, TFTP push, both imports, and MCP from Claude Code.

- [ ] **Commit** `docs: README and smoke checklist`.
