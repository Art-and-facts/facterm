# Stage 5: Simulated devices, AI panel, Quick scan Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Parity with the Electron app for the remaining features:
- simulated Linux and Cisco devices with a line editor, a virtual filesystem and explorer support;
- the AI chat panel (Anthropic, OpenAI, Gemini, local OpenAI-compatible) with redaction;
- Quick scan and AI Analyze of device output.

Every baseline §10 bug in these areas is fixed rather than ported.

**Architecture:**
- **Sims** run inside `facterm-transports::sim`, next to the other transports:
  - `editor` (shared line editor);
  - `vfs` (in-memory tree);
  - `linux` and `cisco` (interpreters);
  - `SimTransport` (implements `Transport`, plus a `FileBackend` over the VFS for Linux).
- **Pure logic in `facterm-core`:**
  - `redact` (obfuscation);
  - `parsers` (quick device parse);
  - `ai` (request building, reply parsing, error mapping; no I/O).
- **HTTP lives in the app crate**, through a rustls-based client that pulls in neither OpenSSL nor `aws-lc-sys`. The candidates are `reqwest` with rustls and ring, or `ureq` 3 on a blocking thread. Pick whichever passes the dependency guard.
- **New app UI:**
  - the AI panel (384 px, right side);
  - the analysis dialog;
  - Simulated enabled in the session dialog;
  - sample sims seeded on first run when nothing was imported.

**Spec:**
- Design Goal 1 (parity).
- Baseline §4 (sims, including §4.1–4.5), §6 (AI and obfuscation), §7 (parsers), §9.11 (AI panel), §9.12 (analysis dialog), and §10 items 1–4, 9, 13, 14 and 16.
- The Electron sources `src/main/sim/*.ts`, `src/main/ai.ts`, `src/shared/obfuscate.ts` and `src/shared/deviceParsers.ts` are the behavioural reference.

## Global Constraints

- **Sims never touch the network or the real disk**, except when the explorer uploads or downloads to real local files.
- **Fix, do not port:**

  | Bug | Fix |
  |---|---|
  | §10.13: Linux `rmdir` deleted files | refuse with `rmdir: failed to remove 'x': Not a directory` |
  | §10.13: `mv` refused to overwrite | `mv` overwrites |
  | §10.13: `grep -n` numbered the filtered lines | `grep -n` numbers original lines |
  | §10.13: `grep` took only one file | `grep` takes several files, each line prefixed `file:` |
  | §10.13: `ping` and `traceroute` failed in pipes and redirects | they work there |
  | §10.13: `cat` printed raw binary | `cat` on binary prints `cat: x: binary file` |
  | §10.14: Cisco one-letter `e` or `l` logged out | `e` and `l` are ambiguous (`% Ambiguous command`) |
  | §10.14: Cisco invalid-input caret was fake | the caret marks the first unknown word |
  | §10.14: `clear` offered but not implemented | `clear` is implemented (`clear counters`, `clear screen`) |
  | §10.14: ping did not resolve hostnames | ping resolves known lab hostnames |
  | §10.16: VFS state lost on every reconnect | VFS state survives reconnect: the VFS is kept per profile id for the app's lifetime |
  | §10.9: `cd here` failed on the sim | `cd here` works on the sim (`cd --` is accepted) |

- **Redaction fixes all of §10.1:**
  - `enable secret 5 <hash>` and `password 7 <hash>` leak no hash;
  - `key=value` with no spaces is redacted;
  - `-p` is redacted only after `sshpass`, `mysql` and `-p<value>` forms;
  - paths are never treated as tokens;
  - IPv6 global addresses are redacted;
  - SNMP communities are redacted.
- **AI context is the last 400 lines** (§10.2), capped at 60 000 characters, redacted. The panel shows "sending the last N lines (redacted)".
- **Model-not-found mapping only on 404** (§10.3).
- **AI insert is never broadcast and never runs** (§10.4):
  - multi-line text is a bracketed paste with no trailing newline;
  - one line is inserted without Enter;
  - `Source::AiInsert` goes through the router.
- **AI keys live in the secret store** (`ai/<provider>`). Keys never appear in logs or Debug output.

## Review Focus

1. **An AI provider that is down, slow, or answering with HTML.** A readable mapped error within 60 s, and the UI stays responsive (requests run off the UI thread).
2. **Redaction misses on real device configs.** A test fixture of a realistic IOS running-config, with secrets of every type, contains no secret after redaction.
3. **Sim line editor with escape sequences split across inputs, or a long paste.** No panic and the correct buffer.
4. **The Cisco sim's mode transitions** (`enable`, `conf t`, `interface`, `end`, `exit`) and the prompt in each mode.
5. **Quick scan on a buffer with prompts that are not device prompts** (a Linux `$` prompt). It returns "not recognized", not garbage.

---

### Task 1: Redaction

**Files:** `crates/facterm-core/src/redact.rs` and `tests/redact.rs`, including the fixture `tests/fixtures/ios-running-config.txt`.

**Produces:**
- `redact(text: &str) -> String`, which applies:
  - PEM blocks;
  - tokens of 32 or more characters made of `[A-Za-z0-9+=_-]` (no `/`);
  - passwords, with all Cisco forms: `enable secret [0-9] x`, `password [0-9] x`, `username x secret 9 y`, `snmp-server community x`, `key 7 x`, `pre-shared-key`, `tacacs-server key`, and `key=value`;
  - IPv4 except RFC 1918;
  - global IPv6.
- `tail_lines(text, n, max_chars) -> String`.

- [ ] **Tests:**
  - `pem_and_tokens`
  - `cisco_secret_types_leak_no_hash`
  - `key_equals_value`
  - `dash_p_only_for_password_tools`
  - `paths_are_kept`
  - `public_ip_redacted_private_kept`
  - `ipv6_global_redacted_link_local_kept`
  - `fixture_has_no_secrets`
  - `tail_lines_caps`
- [ ] **Commit** `feat(core): redaction with the baseline bugs fixed`.

### Task 2: Device parsers (Quick scan)

**Files:** `crates/facterm-core/src/parsers.rs` and its tests.

**Produces:**
- `DeviceAnalysis{vendor, model, os_version, hostname, interfaces: Vec<Iface{name, status: Up|Down|AdminDown|Unknown, ip: Option<String>, description: Option<String>}>, neighbors: Vec<Neighbor{local_port, remote_device, remote_port}>, notes: Vec<String>}`.
- `quick_parse(buffer) -> Option<DeviceAnalysis>`, following baseline §7 exactly: the vendor table, the hostname from the last prompt, and Cisco `show ip interface brief` and Juniper `show interfaces terse`.
- `parse_ai_reply(text) -> Result<DeviceAnalysis, String>`, following baseline §6: the fenced block, then `{…}`, then coercion.

- [ ] **Tests:**
  - `cisco_ip_int_brief`
  - `juniper_terse`
  - `vendor_detection`
  - `linux_prompt_not_device`
  - `prompt_without_table_note`
  - `ai_reply_fenced_and_bare`
  - `ai_reply_coercion`
  - `ai_reply_invalid_json_message`
- [ ] **Commit** `feat(core): device quick parse and AI reply parsing`.

### Task 3: AI requests (pure)

**Files:** `crates/facterm-core/src/ai.rs` and its tests.

**Produces:**
- `Provider{OpenAi, Anthropic, Gemini, Local}`.
- `AiConfig{provider, model, base_url}`.
- `ChatMsg{role, content}`.
- `build_chat(cfg, key, history, context) -> HttpReq{url, headers, body_json}`.
- `build_analysis(cfg, key, context) -> HttpReq`.
- `parse_reply(provider, body) -> Result<String, String>`.
- `map_error(provider, base_url, model, status: Option<u16>, body) -> String`, following baseline §6, with the 404-only model rule.
- The chat system prompt and ANALYSIS_INSTRUCTIONS verbatim from the baseline.
- Default models: gpt-4o-mini, claude-sonnet-5, gemini-2.5-flash.

- [ ] **Tests:**
  - `each_provider_request_shape`
  - `gemini_key_in_url_and_roles`
  - `local_bearer_only_with_key`
  - `reply_paths`
  - `error_mapping_rules` (including "model" mentioned without a 404, which is not model-not-found)
- [ ] **Commit** `feat(core): AI request building and error mapping`.

### Task 4: Sim line editor and VFS

**Files:** `crates/facterm-transports/src/sim/{mod.rs, editor.rs, vfs.rs}` and their tests.

**Produces:**
- `Editor::new(prompt)`.
- `feed(&mut self, bytes) -> Vec<EditorEvent{Output(Vec<u8>), Line(String), Interrupt, Eof, Complete(String /*buf to cursor*/)}>`.
- `complete(&mut self, start, options) -> Vec<u8>`.
- `set_prompt`.
- History, and every key in the baseline §4.1 table.
- `Vfs` (directories and files with mode, owner and mtime):
  - `resolve(cwd, path)`, `list`, `read`, `write`, `mkdir_p`, `remove`, `rename`, `stat`;
  - `seed_linux(user, role)`, following baseline §4.3.

- [ ] **Tests:**
  - `typing_and_enter`
  - `history_up_down_skips_duplicates`
  - `ctrl_keys`
  - `arrows_home_end_delete`
  - `split_escape_sequences`
  - `long_paste`
  - `completion_single_multi_common_prefix`
  - VFS: `vfs_paths_and_ops` and `rename_overwrites`
- [ ] **Commit** `feat(sim): line editor and virtual filesystem`.

### Task 5: Linux sim

**Files:** `sim/linux.rs` and its tests.

Port the commands in `src/main/sim/linux.ts` (baseline §4.2): `ls`, `cd`, `pwd`, `cat`, `echo`, `mkdir`, `rmdir`, `rm`, `mv`, `cp`, `touch`, `grep`, `head`, `tail`, `wc`, pipes, redirects, `ps`, `top`, `df`, `free`, `uptime`, `whoami`, `hostname`, `ip`, `ifconfig`, `ping`, `traceroute`, `systemctl`, `uname`, `date`, `history`, `clear`, `exit`, `help`, and every other command the TS file supports. Apply the §10.13 fixes from the Global Constraints.

- [ ] **Tests:** one test per command group, plus each §10.13 fix as its own test.
- [ ] **Commit** `feat(sim): Linux simulator`.

### Task 6: Cisco sim

**Files:** `sim/cisco.rs` and its tests.

Port `src/main/sim/cisco.ts` (baseline §4.4):
- modes: user, enable, config and config-if;
- `show version`, `show ip interface brief`, `show running-config`, `show interfaces`, `show cdp neighbors`, `show vlan brief`, `ping`, `traceroute`, abbreviations, `?` help and Tab completion;
- the §10.14 fixes.

- [ ] **Tests:**
  - `modes_and_prompts`
  - `abbreviations_and_ambiguity`
  - `caret_marks_unknown_word`
  - `show_commands`
  - `config_changes_show_in_running_config`
  - `clear_counters`
  - `ping_hostname`
- [ ] **Commit** `feat(sim): Cisco IOS simulator`.

### Task 7: Sim transport, file backend, app wiring

**Files:** `sim/mod.rs` (`SimTransport`, `SimFs`), `connect.rs`, `session_dialog.rs` (Simulated enabled: flavor and address) and `app.rs` (seeding).

- **Boot:** 350 ms, then the banner, then the prompt.
- **Resize** updates the columns used by `ls`.
- **Linux sims** offer a `Files(SimFs)` backend.
- **VFS store:** one VFS per profile id, kept in an `Arc<Mutex<HashMap>>` owned by the app (§10.16).
- **Seeding:** when `sessions.json` was missing and no Electron data was imported, the four sample sims of baseline §1.5 are added to a "Simulated Lab" folder.

- [ ] **Tests:**
  - `sim_session_boot_and_command`
  - `ctrl_d_logs_out`
  - `vfs_survives_reconnect`
  - `simfs_list_read_write`
  - `seed_only_on_fresh_install`
- [ ] **Commit** `feat: simulated sessions`.

### Task 8: AI panel and analysis dialog

**Files:** `crates/facterm/src/ai_client.rs` (HTTP), `ui/ai_panel.rs`, `ui/analysis.rs` and `app.rs`.

- **AI panel** (baseline §9.11):
  - provider, model, base URL (local) and key (stored in the secret store);
  - chat history; "Include terminal output" toggle (on);
  - per-message actions: Copy, Insert into terminal (bracketed paste, no Enter), Run (inserts plus Enter, behind an explicit button and confirm);
  - toggle with Cmd+I / Ctrl+Shift+I.
- **Requests** run on the tokio runtime, with a 60 s timeout.
- **Analysis dialog** (baseline §9.12):
  - Quick scan (local parse) and Analyze (AI);
  - vendor / model / OS / hostname, interfaces table, neighbors and notes;
  - Copy as JSON.
- **Commands:** "Quick scan device output" and "Analyze device with AI", in the palette and the pane menu.

- [ ] **Tests:**
  - `client_maps_http_errors` (a local mock HTTP server on 127.0.0.1)
  - `client_timeout`
  - `insert_is_bracketed_without_enter`
  - `context_is_tail_and_redacted`
- [ ] **Commit** `feat(app): AI panel, Quick scan and Analyze`.
