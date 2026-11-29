# Stage 2: sessions library, SSH, SFTP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** At the end of this stage the owner can:
- open the Rust app and find their Electron sessions already imported;
- connect to real SSH devices, including through jump hosts and with agent or key authentication;
- browse and transfer files over SFTP;
- manage saved sessions and known hosts.

**Architecture:**
- **facterm-core**, with no UI code, gains:
  - the session library (profiles and folders);
  - the secret store (OS keychain, with an encrypted-file fallback);
  - known hosts;
  - the `FileBackend` abstraction;
  - the netpet importer.
- **facterm-transports** gains:
  - `SshTransport` (russh, with jump hosts chained through `direct-tcpip` channels);
  - an SFTP backend that reuses the shell's SSH connection;
  - a local filesystem backend;
  - the transfer engine.
- **The app** gains:
  - a toolbar, a sessions sidebar and the session dialog;
  - a status bar and confirm/prompt dialogs;
  - the explorer panel and a settings window (known hosts, OSC 52).

**Tech Stack:**
- russh 0.65, built with `default-features = false` and features `ring`, `rsa`, `flate2`, `des`.
- russh-sftp 4.
- keyring 4 with feature `v1`.
- rfd 0.18 for native file dialogs.
- chacha20poly1305, used for the fallback secret file.
- aes 0.9, cbc 0.2, pbkdf2 0.13 and sha2 0.11 for the netpet decryption. Use one RustCrypto release set whose `cipher`/`digest` versions agree.
- uuid 1 (v4) for new ids.
- base64 0.22 or newer.

**Spec:**
- `docs/superpowers/specs/2026-11-27-facterm-rust-rewrite-design.md`, the binding authority. Read Goals 1, 6 and 10, Storage, and "Decisions settled".
- `docs/superpowers/specs/2026-11-27-electron-baseline-spec.md`, the behaviour to reach parity with: §1.1–1.6, §2, §5, §9.2–9.7, §9.9, §9.10 and §9.13, with the §10 bugs fixed.

## Global Constraints

- **No OpenSSL and no `aws-lc-sys`.**
  - The CI guard must also fail on `aws-lc-sys` (it needs CMake/NASM on Windows).
  - Use the russh `ring` backend.
- **Platforms:** macOS 12+ (arm64/x86_64), Windows 10 1809+ x86_64, Linux x86_64 X11 and Wayland. All four CI jobs must be green.
- **Secrets never go into JSON files or layout snapshots.**
  - Session passwords, key passphrases and AI keys go through `SecretStore`.
  - When no keychain is available, the UI must say so ("weaker").
- **Storage:**
  - Non-secret files: `sessions.json`, `known_hosts.json`, `settings.json`, `workspaces.json`.
  - Each file is versioned and written atomically through the existing `Store`.
- **Nothing auto-connects on launch.** Restored panes are idle, and Enter connects.
- **SSH output reaches the terminal as raw bytes.** Never decode per chunk (§10.10).
- **Legacy algorithms are opt-in per session.** DSA-only servers get the error: `This device only offers DSA host keys, which facterm does not support. Use Telnet or a serial console.`
- **Shortcuts:**
  - Cmd on macOS; Ctrl+Shift on Windows and Linux.
  - A bare Ctrl+letter is never taken from the shell.
  - New in this stage: Cmd+B / Ctrl+Shift+B toggles the sidebar, Cmd+Shift+E / Ctrl+Shift+E toggles the explorer, Cmd+N / Ctrl+Shift+N opens a new session.
- **Copy text is in English**, as written in the baseline and quoted in this plan.
- **Commit messages are conventional (`feat:`, `fix:`) with no AI attribution lines.**

## Review Focus

1. **Unreachable host, DNS failure, or a server that drops the connection during auth.** The pane must reach `Error` with a readable message within 20 s (connect timeout) and never stay in "connecting". A test is in Task 5.
2. **A failing jump host.** The error names the hop (`jump host bastion (10.0.0.5:22): …`). A changed host key on a hop is refused like on the target. Tests are in Task 6.
3. **A saved session edited or deleted while panes use it.**
   - Connecting uses the library's current version.
   - A deleted profile falls back to the pane's snapshot, which has no secrets, so the password is asked in the terminal.
   - A test is in Task 9.
4. **Keychain write failure or no keychain.**
   - Saving a session must not drop the password silently: it shows a notice and keeps the profile.
   - The dialog footer says which store is in use.
   - A test is in Task 2.
5. **Directory listings.**
   - A directory with 10 000 entries renders at most 4 000 rows and says so.
   - A name with spaces, quotes or non-ASCII survives list, rename, download and "cd here" quoting.
   - Tests are in Tasks 7 and 11.

---

## File Structure

```
crates/facterm-core/src/
  profile.rs        MODIFY  SessionKind gains Ssh{..} and Sim{..}; SshAuth; Hop
  library.rs        CREATE  Library {profiles, folders} + folder ops + search + quick-connect parse
  secrets.rs        CREATE  SecretStore trait, KeyringStore, FileStore, MemoryStore, select_store()
  known_hosts.rs    CREATE  KnownHosts, fingerprint(), check()/trust()/remove()
  files.rs          CREATE  FileBackend trait, FsInfo, FileEntry, mode_string, format_size, join/parent
  import/mod.rs     CREATE  ImportReport
  import/netpet.rs  CREATE  locate + decrypt + map netpet-config.json
  transport.rs      MODIFY  Event::Files(Arc<dyn FileBackend>)
crates/facterm-core/tests/
  library.rs, secrets.rs, known_hosts.rs, netpet.rs, fixtures/netpet-config.json (generated, encrypted)
crates/facterm-transports/src/
  ssh/mod.rs        CREATE  SshTransport (Transport impl), connect chain, shell loop
  ssh/auth.rs       CREATE  auth order, in-terminal prompt line editor, agent connect per OS, ~ expansion
  ssh/algos.rs      CREATE  modern / legacy Preferred sets, DSA detection
  sftp.rs           CREATE  SftpBackend (FileBackend over russh-sftp)
  localfs.rs        CREATE  LocalFs (FileBackend over tokio::fs)
  transfers.rs      CREATE  TransferEngine: plan, queue, progress, cancel
crates/facterm-transports/tests/
  support/mod.rs    CREATE  in-process russh server (+ SFTP subsystem over a tempdir)
  ssh.rs, sftp.rs, transfers.rs, localfs.rs
crates/facterm/src/
  library.rs        CREATE  LibraryState: Library + Store + SecretStore glue, save with secrets
  connect.rs        CREATE  transport_for(profile, deps) -> Box<dyn Transport>
  ui/toolbar.rs     CREATE  36px toolbar incl. quick connect
  ui/sidebar.rs     CREATE  sessions tree, search, keyboard, context menus, drag source
  ui/session_dialog.rs CREATE
  ui/dialogs.rs     CREATE  confirm / prompt modal state machine
  ui/statusbar.rs   CREATE  24px status bar
  ui/explorer.rs    CREATE  file panel + transfers list
  ui/settings.rs    CREATE  settings window: theme, font, OSC 52, known hosts, secret store, import
  session.rs        MODIFY  start() takes a ready Box<dyn Transport>; keeps Files handle per pane
  settings.rs       MODIFY  sidebar, sidebar_w, explorer_w, expanded, osc52_clipboard
  app.rs            MODIFY  wire everything; tab.explorer flag
  shortcuts.rs      MODIFY  ToggleSidebar, ToggleExplorer, NewSession, QuickConnect focus
crates/facterm-core/src/workspace.rs MODIFY Tab gains `explorer: bool` (serde default false)
```

---

### Task 1: Profiles and the session library

**Files:**
- Modify: `crates/facterm-core/src/profile.rs`
- Create: `crates/facterm-core/src/library.rs`
- Test: `crates/facterm-core/tests/library.rs`

**Interfaces:**
- Produces:
  - `SessionKind`, serde-tagged `"type"` and lowercase:
    - `Local{shell: Option<String>}`
    - `Ssh(SshProfile)`
    - `Sim{flavor: SimFlavor, host: String, username: String}`
  - `SshProfile{host: String, port: u16 /*22*/, username: String, auth: SshAuth, key_path: Option<String>, jumps: Vec<String> /*profile ids, in hop order*/, keepalive_secs: u32 /*15*/, legacy_algorithms: bool}`
  - `SshAuth{Password, Key, Agent}` (default Password)
  - `SimFlavor{Linux, Cisco}`
  - `SessionProfile::type_label()` returns "SSH", "LOCAL" or "SIM".
  - `Library{version, profiles: Vec<SessionProfile>, folders: Vec<String>}`, which implements `Versioned` (VERSION 1, FILE "sessions"), with these methods:
    - `upsert(p)`
    - `remove(id) -> Option<SessionProfile>`
    - `get(id) -> Option<&SessionProfile>`
    - `move_profile(id, folder)`
    - `create_folder(path)`
    - `rename_folder(from, to)`
    - `delete_folder(path)`
    - `duplicate(id, new_id) -> Option<String>`
  - Free functions:
    - `folder_ancestors(&str) -> Vec<String>`
    - `normalize_folder(&str) -> String`
    - `matches_filter(&SessionProfile, &str) -> bool`
    - `parse_quick_connect(&str) -> Option<QuickTarget{user: Option<String>, host: String, port: u16}>`
    - `new_id() -> String` (uuid v4)

- [ ] **Step 1: Write failing tests** in `tests/library.rs`:
  - `ancestors_are_added_on_upsert`: upsert with folder `"a/b/c"`; the folders list is `["a","a/b","a/b/c"]`.
  - `rename_folder_remaps_prefix_and_merges`:
    - Setup: folders `a`, `a/x`, `b`; a profile in `a/x`.
    - `rename_folder("a","b")` gives folders `["b","b/x"]` (deduped) and the profile's folder is `"b/x"`.
  - `delete_folder_moves_sessions_to_deleted_folders_parent`: profiles in `a/b` and `a/b/c`; `delete_folder("a/b")` leaves both in `"a"`, and `a/b` and `a/b/c` are gone.
  - `normalize_folder_trims_parts`: `" Prod / EU //"` becomes `"Prod/EU"`.
  - `filter_requires_every_word`:
    - `"prod rtr"` matches name `"edge-rtr"` in folder `"Prod"`.
    - `"prod sw"` does not.
    - A sim profile matches `"simulated"`.
  - `quick_connect_forms`:
    - `"admin@10.0.0.1:2222"` gives user `admin`, port 2222.
    - `"host"` gives port 22.
    - `"[2001:db8::1]:22"` gives host `2001:db8::1`.
    - `"root@[::1]"` gives host `::1`.
    - `"h:0"`, `"h:70000"`, `"a b"` and `""` give `None`.
  - `duplicate_appends_copy`: the name gets `" copy"`, the new id is used, and the folder is kept.
  - `ssh_profile_roundtrips_json`: serialize, then deserialize, and the result equals the original.
  - `local_profile_json_from_stage1_still_loads`: `{"id":"local","name":"Local shell","folder":"","color":null,"kind":{"type":"local","shell":null}}` deserializes.
- [ ] **Step 2: Run** `cargo test -p facterm-core --test library`. Expected: FAIL to compile, because `library` does not exist.
- [ ] **Step 3: Implement** `profile.rs` and `library.rs` to the Interfaces above, using the rename and delete semantics of baseline §1.2.
- [ ] **Step 4: Run** `cargo test -p facterm-core`. Expected: all pass, including the stage-1 tests.
- [ ] **Step 5: Commit** `feat(core): session library with folders, search and quick-connect parsing`.

### Task 2: Secret store

**Files:**
- Create: `crates/facterm-core/src/secrets.rs`
- Test: `crates/facterm-core/tests/secrets.rs`
- Modify: root `Cargo.toml` (keyring, chacha20poly1305, rand) and `crates/facterm-core/Cargo.toml`

**Interfaces:**
- Produces:
  - `trait SecretStore: Send + Sync` with:
    - `get(&self, key: &str) -> Result<Option<String>, SecretError>`
    - `set(&self, key: &str, value: &str) -> Result<(), SecretError>`
    - `delete(&self, key: &str) -> Result<(), SecretError>`
    - `kind(&self) -> StoreKind`
  - `StoreKind{Keychain, EncryptedFile, Memory}`, with `is_weak()` returning true for `EncryptedFile`.
  - `KeyringStore::new(service = "facterm")`.
  - `FileStore::open(dir) -> Result<FileStore>`:
    - Files: `secrets.bin` (ChaCha20-Poly1305 encrypted JSON map, with a 12-byte nonce prefix) and `secret.key` (32 random bytes, mode 0600 on Unix).
    - It holds an in-memory map and writes atomically.
  - `MemoryStore::default()`.
  - `select_store(dir, keychain_ok: bool) -> Arc<dyn SecretStore>`.
  - `keychain_available() -> bool`: `keyring::Entry::store_status().is_ok()` plus a probe that sets and deletes `facterm-probe`.
  - Key naming: `secret_key(profile_id, Secret::Password | Secret::Passphrase)` gives `"<id>/password"` or `"<id>/passphrase"`; AI keys use `"ai/<provider>"`.

- [ ] **Step 1: Write failing tests:**
  - `file_store_roundtrip_and_persists` (reopen from the same dir).
  - `file_store_ciphertext_has_no_plaintext`: the bytes of `secrets.bin` do not contain `"hunter2"`.
  - `file_store_wrong_key_is_error_not_panic`: overwrite `secret.key`, then `open` gives `Err`.
  - `select_store_falls_back_when_no_keychain`: `select_store(dir, false).kind() == EncryptedFile`.
  - `delete_missing_is_ok`.
  - `#[ignore] keyring_roundtrip`: a manual test against the real OS keychain.
- [ ] **Step 2: Run** `cargo test -p facterm-core --test secrets`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** If `FileStore::open` fails because the file is corrupt, move `secrets.bin` aside with the `.bad-<ts>` suffix used by `Store`, then return `Err` so the app shows a notice.
- [ ] **Step 4: Run** `cargo test -p facterm-core`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): secret store (OS keychain, encrypted-file fallback)`.

### Task 3: Known hosts

**Files:**
- Create: `crates/facterm-core/src/known_hosts.rs`
- Test: `crates/facterm-core/tests/known_hosts.rs`

**Interfaces:**
- Produces:
  - `KnownHosts{version, entries: Vec<HostEntry>}` with FILE "known_hosts", implementing `Versioned`.
  - `HostEntry{host: String, port: u16, algorithm: String, fingerprint: String, added: String /*RFC3339*/}`.
  - `fingerprint(key_blob: &[u8]) -> String`: `"SHA256:"` + base64-standard-no-pad(sha256(blob)).
  - `check(&self, host, port, fingerprint) -> HostCheck{Trusted, Unknown, Changed{expected: String}}`.
  - `trust(&mut self, host, port, algorithm, fingerprint)`, which replaces any entry for `host:port`.
  - `remove(&mut self, host, port) -> bool`.
  - `changed_message(host, port, expected, got) -> String` returns exactly: `HOST KEY CHANGED for {host}:{port}. Expected {expected}, got {got}. Connection refused: this may be a man-in-the-middle attack. Remove the old key in Settings → Known hosts if the change is expected.`

- [ ] **Step 1: Write failing tests:**
  - `fingerprint_matches_openssh_format`: use a fixed ed25519 public key blob from a test vector. Generate it once with `ssh-keygen -lf` and paste the expected `SHA256:` string into the test.
  - `unknown_then_trusted`.
  - `changed_reports_expected`.
  - `trust_replaces_existing`.
  - `remove_returns_false_when_absent`.
  - `ipv6_host_and_port_are_distinct_keys`.
- [ ] **Step 2: Run.** Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p facterm-core`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): known hosts with OpenSSH-style fingerprints`.

### Task 4: Importing netpet-config.json

**Files:**
- Create: `crates/facterm-core/src/import/mod.rs` and `crates/facterm-core/src/import/netpet.rs`
- Create: `crates/facterm-core/tests/fixtures/gen-netpet.mjs` and the generated `crates/facterm-core/tests/fixtures/netpet-config.json`
- Test: `crates/facterm-core/tests/netpet.rs`

**Interfaces:**
- Consumes:
  - `Library` (Task 1).
  - `SecretStore` and `secret_key` (Task 2).
  - `KnownHosts` (Task 3).
- Produces:
  - `netpet_dir() -> Option<PathBuf>`: the env var `FACTERM_USER_DATA` if set; otherwise `<config_dir>/netpet`, per baseline §1.5 for each OS.
  - `decrypt(bytes: &[u8]) -> Result<serde_json::Value, ImportError>`, per baseline §1.6:
    - Format: IV(16), then `:`, then AES-256-CBC.
    - Key: PBKDF2-HMAC-SHA512 with password `"netpet-local-v1"`, salt `String::from_utf8_lossy(iv).as_bytes()`, 10 000 iterations, 32 bytes.
    - If decryption fails, fall back to parsing the bytes as plain JSON.
  - `import(value, &mut Library, &dyn SecretStore, &mut KnownHosts) -> ImportReport`.
  - `ImportReport{added: usize, skipped_existing: usize, secrets_stored: usize, known_hosts: usize, problems: Vec<String>}`.
  - Mapping rules:
    - Keep each profile's id.
    - An existing id is skipped and counted.
    - Apply the baseline §1.1 defaults.
    - `authMethod privateKey` becomes `Key`.
    - A password or passphrase goes to `SecretStore`, never into `Library`.
    - Sim profiles become `SessionKind::Sim`.
    - `knownHosts` entries `"host:port" → fp` become `trust(host, port, "unknown", fp)`. Split on the last `:`.
    - `aiSettings.apiKey` goes to `"ai/<provider>"`. The rest is returned in `ImportReport.ai` as `Option<AiImport{provider, model, base_url}>` for the app to put in settings.

- [ ] **Step 1: Generate the fixture with the real library**, not a reimplementation:
  - In the scratchpad: `npm init -y && npm i conf@10`.
  - `gen-netpet.mjs` uses `new Conf({cwd: <out>, configName: 'netpet-config', encryptionKey: 'netpet-local-v1', projectName: 'x'})`.
  - Data to set:
    - Two SSH profiles: one with a password, one with `privateKey` + `privateKeyPath` `~/.ssh/id_ed25519` + a passphrase.
    - One local profile and one sim (cisco) profile.
    - Folders `["Lab","Lab/Core"]`.
    - `knownHosts {"10.0.0.1:22": "SHA256:abc"}`.
    - `aiSettings {provider:'anthropic', apiKey:'sk-test', model:'m'}`.
  - Copy the file into `tests/fixtures/` and commit both the script and the output.
- [ ] **Step 2: Write failing tests:**
  - `decrypts_conf_fixture`: the value has 4 profiles.
  - `plain_json_falls_back`.
  - `garbage_is_error`.
  - `import_maps_profiles_and_folders`.
  - `import_moves_secrets_to_store_not_library`: `serde_json::to_string(&lib)` contains no `"hunter2"`, and the store has `"<id>/password"`.
  - `import_twice_skips_existing`.
  - `import_known_hosts_and_ai_key`.
  - `netpet_dir_honours_env`.
- [ ] **Step 3: Run** `cargo test -p facterm-core --test netpet`. Expected: FAIL to compile.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** `cargo test -p facterm-core`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(core): import sessions, secrets and known hosts from the Electron app`.

### Task 5: SSH transport (direct connection)

**Files:**
- Create: `crates/facterm-transports/src/ssh/mod.rs`, `ssh/auth.rs` and `ssh/algos.rs`
- Create: `crates/facterm-transports/tests/support/mod.rs` and `crates/facterm-transports/tests/ssh.rs`
- Modify:
  - Root `Cargo.toml`: russh `default-features = false`, features `["ring","rsa","flate2","des"]`.
  - `.github/workflows/rust.yml`: the guard also rejects `aws-lc-sys`.

**Interfaces:**
- Consumes:
  - `Transport`, `Control`, `Event` and `TermSize`.
  - `KnownHosts`, `fingerprint` and `changed_message` (Task 3).
- Produces:
  - `SshTarget{name: String, host: String, port: u16, username: String, auth: SshAuth, key_path: Option<String>, password: Option<String>, passphrase: Option<String>, legacy: bool}`.
  - `SshConfig{target: SshTarget, jumps: Vec<SshTarget>, keepalive: Duration, connect_timeout: Duration /*20s*/}`.
  - `trait HostKeys: Send + Sync`, with `check(host, port, fp) -> HostCheck` and `trust(host, port, alg, fp)`. The app implements it over a `Mutex<KnownHosts>` plus `Store`.
  - `SshTransport::new(cfg: SshConfig, host_keys: Arc<dyn HostKeys>) -> SshTransport`, which implements `Transport`.
  - `expand_tilde(path: &str, home: &Path) -> PathBuf`.
  - `algos::preferred(legacy: bool) -> russh::Preferred`:
    - Legacy adds `diffie-hellman-group14-sha1` and `diffie-hellman-group1-sha1`, `ssh-rsa` (SHA-1), `aes*-cbc` and `3des-cbc`, and `hmac-sha1`.
  - `auth::PromptLine`, the in-terminal line editor from baseline §2:
    - `feed(&mut self, bytes) -> PromptStep{Pending{echo: Vec<u8>}, Done(String)}`.
    - CR or LF submits. DEL/BS erase, echoing `\b \b` when echo is on. Bytes ≥ 0x20 are appended. Other control bytes are ignored.
- Behaviour (baseline §2; the §10.11 fixes are part of this task):
  - Print the dim line `\x1b[2mConnecting to user@host:port …\x1b[0m\r\n`, then the banner with CRLF line endings.
  - **Auth order:**
    1. Key: read `expand_tilde(key_path)`. If the key is encrypted and no passphrase is stored, ask in the terminal with `Passphrase for <path>: `.
    2. Agent:
       - Unix: `SSH_AUTH_SOCK`.
       - Windows: the OpenSSH pipe `\\.\pipe\openssh-ssh-agent`, then Pageant.
       - Each identity is tried.
       - If no agent is available, fail with a message naming what was tried.
    3. Password: the stored one; otherwise ask in the terminal with `<user>@<host>'s password: `.
    4. Keyboard-interactive, always offered: answer the first password-like prompt from the stored password, and ask in the terminal for the rest.
  - **Host keys (TOFU):**
    - The check happens in `check_server_key`.
    - An unknown key is accepted but **stored only after auth succeeds**. Then print yellow `New host key trusted on first use: <fp>`.
    - A changed key is refused with `changed_message`.
  - **Shell:** open it with `xterm-256color` and the pane size. Send `Connected` when the shell channel opens. `Resize` calls `window_change`. Channel data and extended data go out as `Event::Output` raw bytes.
  - **Errors:** print red `\r\n\x1b[31m<msg>\x1b[0m\r\n`, then `Exited{error: Some(msg)}`.
  - **Timeouts and keepalive:** an overall connect timeout via `tokio::time::timeout`; keepalive via `russh::client::Config::keepalive_interval`.
  - **DSA-only servers:** detect a negotiation failure where the server's host-key list contains only `ssh-dss`, and use the Global Constraints message.
- Test server (`tests/support`):
  - `TestServer::start(opts: ServerOpts) -> (addr, TestServer)`, using `russh::server` on `127.0.0.1:0`.
  - Options: accepted password, accepted public key, keyboard-interactive questions, a fixed host key, an echo shell (each line comes back as `got:<line>\r\n`), `direct-tcpip` forwarding, and an SFTP subsystem rooted at a tempdir (used in Task 7).

- [ ] **Step 1: Write failing tests** in `tests/ssh.rs`. Each test runs with `multi_thread`, and every wait has a 15 s timeout.
  - `password_login_and_echo`
  - `wrong_password_reports_error`
  - `password_prompted_in_terminal_when_not_stored`: send `secret\r` after the prompt appears.
  - `keyboard_interactive_two_questions`
  - `key_auth_with_tilde_path`: set `HOME` to the tempdir through an injected home, not the process env.
  - `encrypted_key_prompts_passphrase`
  - `unknown_host_is_trusted_only_after_auth`: with a wrong password, `HostKeys` is never told to trust.
  - `changed_host_key_is_refused`: the error contains `HOST KEY CHANGED`.
  - `unreachable_host_errors_within_timeout`: connect to `127.0.0.1:<closed port>`, with `connect_timeout` 2 s.
  - `server_closing_during_auth_errors`
  - `output_bytes_pass_through_unchanged`: the server writes `"é"` split over two packets, and the test receives the bytes `[0xC3, 0xA9]` in order.
  - `resize_reaches_server`
  - `close_ends_session`
- [ ] **Step 2:** Unit-test `PromptLine` and `expand_tilde` in `auth.rs`, and `preferred(true)` (contains `ssh-rsa` and `diffie-hellman-group14-sha1`) and `preferred(false)` (contains neither) in `algos.rs`.
- [ ] **Step 3: Run** `cargo test -p facterm-transports`. Expected: FAIL to compile.
- [ ] **Step 4: Implement** the transport and the test server.
- [ ] **Step 5: Run** `cargo test -p facterm-transports`. Expected: PASS. Then run `cargo tree -i aws-lc-sys` and `cargo tree -i openssl-sys`. Expected: both report no match.
- [ ] **Step 6: Commit** `feat(ssh): SSH transport with password, key, agent and keyboard-interactive auth`.

### Task 6: Jump hosts

**Files:**
- Modify: `crates/facterm-transports/src/ssh/mod.rs`
- Test: `crates/facterm-transports/tests/ssh.rs`

**Interfaces:**
- Consumes: `SshConfig.jumps`, in hop order.
- Produces the connect chain:
  - Connect to `jumps[0]`.
  - For each later hop, and finally the target, open `channel_open_direct_tcpip(host, port, "127.0.0.1", 0)` on the previous session. Then call `russh::client::connect_stream(config, channel.into_stream(), handler)`.
  - Each hop does its own host-key check and its own auth, including terminal prompts prefixed `[<hop name>] `.
  - Every hop session is kept alive for as long as the target lives.
  - Errors are prefixed `jump host <name> (<host>:<port>): `.

- [ ] **Step 1: Write failing tests:**
  - `one_jump_host_reaches_target`: two `TestServer`s; the jump server forwards to the target's address.
  - `two_jump_hosts`
  - `jump_auth_failure_names_the_hop`
  - `jump_host_key_change_is_refused`
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p facterm-transports`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ssh): jump hosts over direct-tcpip`.

### Task 7: File backends (local and SFTP)

**Files:**
- Create:
  - `crates/facterm-core/src/files.rs`
  - `crates/facterm-transports/src/localfs.rs`
  - `crates/facterm-transports/src/sftp.rs`
- Modify:
  - `crates/facterm-core/src/transport.rs` (`Event::Files`)
  - `crates/facterm-transports/src/ssh/mod.rs`
- Test:
  - `crates/facterm-core/tests/files.rs`
  - `crates/facterm-transports/tests/localfs.rs`
  - `crates/facterm-transports/tests/sftp.rs`

**Interfaces:**
- Produces (core):
  - `FsInfo{label: FsLabel{Sftp, Local, Sim}, sep: char, home: String}`.
  - `FileEntry{name, is_dir: bool, is_link: bool, size: u64, mtime_ms: i64, mode: String, owner: String}`.
  - `#[async_trait] trait FileBackend: Send + Sync`, with:
    - `info()`
    - `list(path) -> Result<Vec<FileEntry>, String>`: directories first, then names in numeric-aware, case-insensitive order.
    - `stat(path) -> Result<Option<FileEntry>, String>`
    - `mkdir(path)`
    - `rename(from, to)`
    - `remove(path)`: recursive.
    - `reader(path) -> Result<Box<dyn AsyncRead + Send + Unpin>, String>`
    - `writer(path) -> Result<Box<dyn AsyncWrite + Send + Unpin>, String>`
  - Free functions:
    - `mode_string(mode: u32, is_dir, is_link) -> String`
    - `format_size(u64) -> String`, per baseline §9.7.
    - `join(sep, dir, name) -> String`
    - `parent(sep, path) -> String`
    - `cd_command(path, posix: bool) -> String`:
      - POSIX: `cd -- '<path with ' as '\''>'\r`
      - Windows: `cd /d "<path>"\r`, which fixes §10.9.
  - `Event::Files(Arc<dyn FileBackend>)`: the SSH transport sends it once the shell is open. The SFTP session opens lazily on the first call, on the same connection. A failure resets it so the next call retries.
- Produces (transports): `LocalFs::new()` and `SftpBackend` (crate-internal constructor). `home` comes from `canonicalize(".")`, falling back to `/`.

- [ ] **Step 1: Write failing tests:**
  - Core:
    - `mode_string_examples`: `0o755`, dir, gives `drwxr-xr-x`; `0o644`, link, gives `lrw-r--r--`.
    - `format_size_examples`: 0 gives `0 B`; 1023 gives `1023 B`; 1536 gives `1.5 KB`; 150·1024² gives `150 MB`.
    - `cd_command_quotes`: `/tmp/it's here` and `C:\Program Files`.
    - `join_and_parent`
  - `localfs.rs`:
    - `list_sorts_dirs_first_numeric`
    - `remove_is_recursive`
    - `rename_and_stat`
    - `unicode_and_space_names`
  - `sftp.rs` (against `TestServer` with an SFTP root):
    - `ssh_session_emits_files_backend`
    - `sftp_list_mkdir_rename_remove`
    - `sftp_read_write_roundtrip_1mb`
    - `sftp_symlink_is_resolved`
    - `sftp_listing_10k_entries`: completes in under 10 s.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(files): local and SFTP file backends`.

### Task 8: Transfer engine

**Files:**
- Create: `crates/facterm-transports/src/transfers.rs`
- Test: `crates/facterm-transports/tests/transfers.rs`

**Interfaces:**
- Consumes: `FileBackend` (Task 7).
- Produces:
  - `TransferEngine::new(max_concurrent = 2)`.
  - `start(&self, direction: Direction{Up, Down}, src: Arc<dyn FileBackend>, src_path, dst: Arc<dyn FileBackend>, dst_dir) -> TransferId`.
  - `cancel(id)`.
  - `subscribe() -> tokio::sync::broadcast::Receiver<TransferEvent>`.
  - `TransferEvent{id, name, direction, transferred, total, state: Queued | Active | Done | Error(String) | Cancelled}`.
  - `existing_names(dst, dst_dir, names) -> Vec<String>`, for the overwrite confirm (baseline §5).
- Behaviour:
  - Planning is recursive: a directory produces `mkdir`, with "already exists" ignored, which merges.
  - Files are copied in 256 KiB chunks.
  - Progress events are throttled to one per 100 ms, with a final event.
  - Jobs are queued and run with `max_concurrent` at a time, which fixes §10.15.
  - Cancel stops between chunks and deletes the partial file.

- [ ] **Step 1: Write failing tests**, using `LocalFs` on both sides over tempdirs:
  - `copies_tree_and_reports_done`
  - `progress_is_monotonic_and_ends_at_total`
  - `cancel_removes_partial_file`
  - `queue_limits_concurrency`: start 4 jobs; there are never more than 2 `Active` at once.
  - `missing_source_reports_error`
  - `existing_names_lists_conflicts`
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(files): transfer engine with queue, progress and cancel`.

### Task 9: App wiring — library state, connect, secrets, OSC 52

**Files:**
- Create: `crates/facterm/src/library.rs` and `crates/facterm/src/connect.rs`
- Modify:
  - `crates/facterm/src/session.rs`
  - `crates/facterm/src/settings.rs`
  - `crates/facterm/src/app.rs`
  - `crates/facterm-core/src/workspace.rs`

**Interfaces:**
- Consumes: Tasks 1–8.
- Produces:
  - `LibraryState{lib: Library, store: Store, secrets: Arc<dyn SecretStore>, writable: bool}`, with:
    - `load(store, secrets) -> (LibraryState, Option<String /*notice*/>)`
    - `save_profile(p, password: Option<String>, passphrase: Option<String>) -> Result<(), String>`: on a secret failure, it still saves the profile and returns `Err` with the notice text.
    - `delete_profile(id)`: also deletes its secrets.
    - Folder ops that persist immediately.
    - `resolve(&SessionProfile /*snapshot*/) -> SessionProfile`: the library version if present, else the snapshot.
  - `connect::transport_for(profile, &ConnectDeps) -> Result<Box<dyn Transport>, String>`.
    - `ConnectDeps{library: &Library, secrets: &dyn SecretStore, host_keys: Arc<dyn HostKeys>}`.
    - Jumps are resolved by id. A missing jump profile gives `Jump host session "<id>" no longer exists.`
    - A `Sim` profile gives `Simulated sessions are not available in this version yet.`
  - `SessionRuntime::start(pane, Box<dyn Transport>, size)` replaces the stage-1 profile-based start. The stage-1 `start_transport` becomes `start`.
  - `SessionRuntime::files(pane) -> Option<Arc<dyn FileBackend>>`, filled from `Event::Files`.
  - Settings gains:
    - `sidebar: bool` (true)
    - `sidebar_w: f32` (248, clamped 180–520)
    - `explorer_w: f32` (340, clamped 200–640)
    - `expanded: Option<Vec<String>>` (`None` means all expanded on first run)
    - `osc52_clipboard: bool` (false)
    - `ai: Option<AiPrefs>` (provider, model, base_url)
  - `Tab.explorer: bool` (serde default false). It becomes true when a tab is opened from an SSH profile.
- Behaviour:
  - On first launch where `sessions.json` is missing and `netpet_dir()/netpet-config.json` exists:
    - Import automatically.
    - Show the notice `Imported N sessions from the previous facterm (Electron) app.` plus the problems, if any.
  - If the import fails, show a notice. Never crash.
  - OSC 52: `take_clipboard()` output reaches the system clipboard only when `osc52_clipboard` is on.

- [ ] **Step 1: Write failing tests** (unit tests in `library.rs`, `connect.rs` and `session.rs`, using `MemoryStore` and a temp `Store`):
  - `save_profile_puts_password_in_secrets_not_json`
  - `secret_failure_still_saves_profile_and_reports`: a `FailingStore` test double whose `set` errors.
  - `delete_profile_deletes_secrets`
  - `resolve_prefers_library_then_snapshot`
  - `transport_for_missing_jump_is_error`
  - `transport_for_sim_is_clear_error`
  - `files_event_is_kept_per_pane`
  - `osc52_is_ignored_unless_enabled`: a pure function `clipboard_from_remote(enabled, Option<String>) -> Option<String>`.
  - `first_run_imports_netpet_once`: use `FACTERM_USER_DATA` and `FACTERM_DATA_DIR` set to tempdirs through injected paths. The second run does not import again.
- [ ] **Step 2: Run** `cargo test -p facterm`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`. Expected: PASS and clean.
- [ ] **Step 5: Commit** `feat(app): session library, secrets and SSH connect wiring`.

### Task 10: Toolbar, sidebar, session dialog, dialogs, status bar

**Files:**
- Create:
  - `crates/facterm/src/ui/toolbar.rs`
  - `crates/facterm/src/ui/sidebar.rs`
  - `crates/facterm/src/ui/session_dialog.rs`
  - `crates/facterm/src/ui/dialogs.rs`
  - `crates/facterm/src/ui/statusbar.rs`
- Modify:
  - `crates/facterm/src/ui/tabbar.rs`: the theme toggle moves to the toolbar. Tabs get a status dot, a `+N` count and a colour bar.
  - `crates/facterm/src/app.rs`
  - `crates/facterm/src/shortcuts.rs`

**Interfaces:**
- Consumes: `LibraryState` and `transport_for` (Task 9).
- Produces pure, testable helpers, with egui drawing kept thin:
  - `sidebar::rows(lib, filter, expanded) -> Vec<Row{kind: Folder{path, depth, count, open} | Session{id, depth}}>`: folders and sessions are sorted with a numeric-aware comparison.
  - `sidebar::key_nav(rows, selected, key) -> NavResult`: the baseline §9.4 key table.
  - `session_dialog::Form`, with `from_profile`, `validate() -> Result<(), &'static str>` and `into_profile(id)`. Validation follows §9.9: SSH needs a host and a username, and `Key` needs a key path.
  - `dialogs::Modal{Confirm{title, message, danger, on_ok: Action}, Prompt{title, label, value, on_ok}}`.
  - `toolbar::Action`
  - `sidebar::Action`
  - `statusbar::Info`
- Behaviour (baseline §9.3, 9.4, 9.9, 9.10 and 9.13, with these changes):
  - **Toolbar** (36 px): [+ Session], [Local], split right, split down, maximize, explorer, find, quick connect (centred, max 448 px), theme, settings (gear). There is no AI button or palette button yet. Quick-connect profiles are never saved.
  - **Sidebar:**
    - Header: `SESSIONS`, [New folder], [New session].
    - Search box with the placeholder `Filter sessions`.
    - The tree, with context menus as in §9.4.
    - Drag a session onto the tab strip or a pane: use the zones from §9.6.
    - Footer: `N saved · M open`, where M counts **panes**, which fixes §10.19.
    - Expanded folders persist in settings.
    - The width can be dragged.
  - **Session dialog:**
    - Types: [SSH] and [Local shell]. [Simulated] is disabled, with the tooltip `Arrives in a later version`.
    - SSH fields:
      - Host, port and username.
      - Auth [Password | Key file | SSH agent].
      - Key path with a [Browse…] button (rfd). If the dialog cannot open (Linux without a portal), show `File dialog unavailable — type the path.`
      - Passphrase.
      - **Jump hosts:** an ordered list of saved SSH sessions, with add, remove and up/down.
      - `Keep alive every [15] s`.
      - `Allow legacy algorithms (SHA-1, CBC)` with the hint `Only for old devices. Weaker security.`
      - Colour tag.
    - The footer says `Passwords are stored in the system keychain.` or `No system keychain found: passwords are stored in an encrypted file on this computer (weaker).`
    - Buttons: [Cancel], [Save], [Save & connect]. Enter means Save & connect.
    - Editing an existing session shows `••••••` placeholders for stored secrets. An empty field keeps the stored secret, and a [Clear] link removes it.
  - **Status bar** (24 px):
    - Left: the status dot, `[user@]host:port`, and `SSH · real connection` or `LOCAL shell`.
    - Right: active transfers, `cols×rows`, `<font>px`, `N tabs`.
  - **Shortcuts:** ToggleSidebar, ToggleExplorer and NewSession (Global Constraints), plus focus quick connect with Cmd+L / Ctrl+Shift+L.

- [ ] **Step 1: Write failing tests** for the pure helpers:
  - `rows_sorted_numeric_and_nested`: `sw2` sorts before `sw10`.
  - `rows_filter_hides_empty_folders_and_expands_all`
  - `key_nav_left_jumps_to_parent`
  - `key_nav_right_expands_then_moves`
  - `form_validation_messages`
  - `form_roundtrip_keeps_other_type_fields`
  - `form_jumps_cannot_include_self`
  - `open_count_counts_panes`
  - `shortcut_table_has_sidebar_explorer_newsession_per_os`
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement** the helpers, then the egui drawing.
- [ ] **Step 4: Run** `cargo test --workspace` and clippy. Expected: PASS and clean.
- [ ] **Step 5: Smoke run** (debug build): `FACTERM_DATA_DIR=<tmp> FACTERM_USER_DATA=<fixture dir> FACTERM_SMOKE_SHOT=<png>`.
  - Expected: the screenshot shows the toolbar, the sidebar with the imported `Lab/Core` tree, and the status bar.
  - Read the PNG with the zoom tool and check the text and alignment.
- [ ] **Step 6: Commit** `feat(app): toolbar, sessions sidebar, session dialog and status bar`.

### Task 11: Explorer panel, transfers UI, settings window

**Files:**
- Create: `crates/facterm/src/ui/explorer.rs` and `crates/facterm/src/ui/settings.rs`
- Modify: `crates/facterm/src/app.rs`

**Interfaces:**
- Consumes:
  - `SessionRuntime::files` (Task 9).
  - `TransferEngine` (Task 8).
  - `KnownHosts` (Task 3).
- Produces:
  - `explorer::State{path, entries, selection: BTreeSet<String>, anchor, sort: (Col, asc), show_hidden, error, loading, edit: Option<InlineEdit>}`, keyed by **pane id**, so a reconnect keeps the path. This fixes §10.20.
  - Pure helpers:
    - `explorer::sorted(entries, sort) -> Vec<&FileEntry>`
    - `explorer::select_click(state, name, mods)`
    - `explorer::visible_columns(width) -> &[Col]`: Modified from 300 px; Mode and Owner from 430 px.
    - `explorer::context_targets(state, clicked) -> Vec<String>`: the clicked row joins the selection first, which fixes §10.8.
- Behaviour (baseline §9.7, with these changes):
  - The 4 000-row cap shows `Showing 4,000 of N items`.
  - The delete confirm lists names for every backend.
  - Upload uses separate [Upload files…] and [Upload folder…] items, which fixes §10.15.
  - OS file drop uploads (`ctx.input(|i| i.raw.dropped_files)`).
  - Download and overwrite confirm follow baseline §5.
  - **Transfers section:** the last 8 transfers, each with a cancel ✕ while active.
  - After an upload finishes, reload while keeping the selection.
  - Each tab's explorer width is draggable.
  - "cd here" uses `cd_command`, with POSIX quoting for SFTP and the platform form for local.
  - **Settings window:**
    - Theme and font size.
    - `Let remote programs set the clipboard (OSC 52)`, off by default.
    - Secret store kind (with a weaker warning).
    - Known hosts table (host, port, fingerprint, added) with [Remove].
    - [Import from facterm (Electron)…], which reruns the Task 4 import and shows its report.

- [ ] **Step 1: Write failing tests** for the helpers:
  - `sort_dirs_first_each_column`
  - `click_ctrl_shift_selection`
  - `columns_by_width`
  - `context_targets_include_clicked_row`
  - `cap_message_for_large_dirs`
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` and clippy. Expected: PASS and clean.
- [ ] **Step 5: Live check against a real sshd.** On macOS this is `localhost` if Remote Login is on; otherwise use the in-process test server through the debug-only env var `FACTERM_SMOKE_SSH=user:pass@127.0.0.1:port`.
  - Connect.
  - Open the explorer.
  - Upload a file and download it.
  - Take a screenshot.
- [ ] **Step 6: Commit** `feat(app): SFTP explorer, transfers and settings window`.

---

## Rulings made while planning

- **Proxies (SOCKS, HTTP CONNECT, proxy command) move to stage 3**, built once for SSH and Telnet together. Jump hosts cover the common SSH case now. Cost if wrong: a stage-2 user behind a SOCKS-only network cannot connect until stage 3.
- **russh uses the `ring` backend instead of the default `aws-lc-rs`.** aws-lc-sys needs CMake/NASM on Windows, and the spec forbids system build dependencies beyond the basics. Cost if wrong: ring lacks an algorithm we need. AES-GCM and ChaCha20 are covered, as the russh source confirms.
- **The TOFU auto-accept is kept, as in the baseline.** The key is stored only after auth, and the Known hosts UI is added. A first-connect accept/deny prompt is left out to keep the baseline flow. Cost if wrong: one more dialog later.
- **Simulated sessions are imported but cannot be opened until stage 5.** They show a clear error.
