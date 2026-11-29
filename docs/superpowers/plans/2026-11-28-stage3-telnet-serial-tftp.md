# Stage 3: Telnet, Serial, TFTP, proxies Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Network engineers can:
- open Telnet and serial console sessions, with BREAK, survival when a USB adapter is unplugged, and the port chosen at connect time;
- push and pull files with the built-in TFTP server;
- reach SSH and Telnet hosts through SOCKS4/5, HTTP CONNECT or a local proxy command.

**Architecture:**
- **facterm-core** gains:
  - the Telnet, Serial and proxy profile types;
  - `Control::Break`.
- **facterm-transports** gains:
  - `proxy` (a stream through SOCKS4/4a/5, HTTP CONNECT or a child process);
  - `telnet` (an RFC 854 state machine plus the transport);
  - `serial` (the `serialport` crate on blocking threads, like the PTY).
- **A new `facterm-tftp` crate** holds the codec and the server: RFC 1350, 2347, 2348, 2349 and 7440.
- **The app** gains:
  - dialog fields for the new types;
  - a serial port picker for "choose at connect";
  - "Send BREAK";
  - a TFTP window.

**Tech Stack:** serialport 4 (libudev on Linux, already installed in CI) and tokio `process` for proxy commands. Telnet, TFTP and the proxy protocols are written in-house.

**Spec:** `docs/superpowers/specs/2026-11-27-facterm-rust-rewrite-design.md`: Goals 2, 3 and 4, "Decisions settled → Proxies are in v1", and the Platform specifics for serial naming.

## Global Constraints

- Every Global Constraint of the stage 2 plan still applies: no OpenSSL or aws-lc, all three OSes green, secrets only in `SecretStore`, nothing auto-connects, and no AI attribution in commits.
- **Serial port names:**
  - Windows: `COMn`.
  - macOS: `/dev/cu.*` listed before `/dev/tty.*`.
  - Linux: `/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*`.
  - "Permission denied" on Linux explains the `dialout` group (and `uucp` on Arch).
- **Serial settings:**
  - Baud: 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800 or 921600, plus a custom value.
  - Data bits 5–8; stop bits 1 or 2; parity N/O/E/M/S; flow control none, XON/XOFF or RTS/CTS.
- **TFTP:**
  - Writes are off by default.
  - Any path that escapes the root (`..`, absolute paths, drive letters, `\`) is refused with an access-violation error.
  - Port 69 on macOS and Linux needs elevated rights. The UI says so and suggests 6969.
  - A failure to bind is never silent.
- **Telnet:**
  - Options: ECHO, SGA, NAWS, TTYPE (`XTERM-256COLOR`) and BINARY.
  - IAC 0xFF in data is escaped as 0xFF 0xFF in both directions.
  - Keepalive sends IAC NOP.
  - "Return sends" is CR LF (default) or CR NUL.
- **Proxy command:** `%host`, `%port` and `%user` are substituted. The command runs through `sh -c` on Unix and `cmd /C` on Windows.

## Review Focus

1. **A USB serial adapter unplugged mid-session.** The pane shows "disconnected" (Error) within 2 s, never hangs, and Enter reconnects. Test: dropping the pty pair's master mid-session.
2. **TFTP path tricks.** These must all get error code 2, and nothing is written outside the root:
   - `../x`
   - `/etc/passwd`
   - `C:\x`
   - `a\..\..\x`
   - an empty name
   - names with NUL bytes
3. **A Telnet server sending 0xFF inside binary data, or a sub-negotiation split across reads.** Data must stay byte-exact. Tests: the state machine fed one byte at a time.
4. **Proxy failures:** wrong credentials, connection refused, and a proxy command that exits at once. Each is a readable error naming the proxy, within the connect timeout.
5. **A TFTP client that disappears mid-transfer.** The server retries 5 times at the negotiated timeout, then logs an error and frees the slot. The server keeps serving other clients.

---

### Task 1: Profile types and Control::Break

**Files:** `crates/facterm-core/src/profile.rs`, `crates/facterm-core/src/transport.rs`, `crates/facterm-core/src/secrets.rs`, and the tests in `crates/facterm-core/tests/library.rs`.

**Produces:**
- `ProxyKind{Socks4, Socks5, Http, Command}`.
- `ProxyConfig{kind, host, port, username, command}`. The password is stored under the secret key `"<id>/proxy"` (`Secret::ProxyPassword`).
- `SshProfile.proxy: Option<ProxyConfig>`. Serde defaults keep stage-2 files loading.
- `SessionKind::Telnet(TelnetProfile{host, port: 23, newline: Newline{CrLf, CrNul}, keepalive_secs: 60, proxy: Option<ProxyConfig>})`.
- `SessionKind::Serial(SerialProfile{port: Option<String> /*None = choose at connect*/, baud: 9600, data_bits: 8, stop_bits: 1, parity: Parity{None, Odd, Even, Mark, Space}, flow: Flow{None, XonXoff, RtsCts}})`.
- `type_label`: "TELNET" or "SERIAL".
- `matches_filter` covers the host for Telnet and the port name for Serial.
- `Control::Break`. Local and SSH ignore it.

- [ ] **Tests:**
  - `telnet_and_serial_roundtrip_json`
  - `stage2_ssh_json_without_proxy_still_loads`
  - `serial_defaults`
  - `filter_matches_telnet_host_and_serial_port`
- [ ] **Implement.** Run `cargo test --workspace` and expect PASS. **Commit** `feat(core): telnet, serial and proxy profile types`.

### Task 2: Proxy streams

**Files:** `crates/facterm-transports/src/proxy.rs` and `crates/facterm-transports/tests/proxy.rs`, which uses in-process fake SOCKS4, SOCKS5 and HTTP proxies built on tokio listeners.

**Produces:**
- `pub type BoxStream = Box<dyn AsyncReadWrite + Send + Unpin>`.
- `pub async fn connect(target_host, target_port, proxy: Option<&ProxyTarget>, timeout) -> Result<BoxStream, String>`.
- `ProxyTarget{kind, host, port, username, password, command}`.
- `substitute(command, host, port, user) -> String`.
- Behaviour:
  - SOCKS4a is used when the target is a name.
  - SOCKS5 supports no-auth and user/password (RFC 1929).
  - HTTP CONNECT supports Basic auth.
  - A command proxy uses the child's stdin/stdout as the stream and kills the child on drop.
- Errors start with `proxy <host>:<port>: ` (for a command proxy, `proxy command: `).

- [ ] **Tests:**
  - `direct_when_no_proxy`
  - `socks5_no_auth`
  - `socks5_user_pass`
  - `socks5_bad_password_is_named_error`
  - `socks4a_hostname`
  - `http_connect_with_basic_auth`
  - `http_407_is_readable`
  - `proxy_refused`
  - `substitution`
  - `command_proxy_echo` (Unix: `cat` echoes bytes back)
  - `command_exiting_is_error`
- [ ] **Commit** `feat(net): SOCKS4/5, HTTP CONNECT and command proxies`.

### Task 3: SSH through a proxy

**Files:** `ssh/mod.rs`, `connect.rs` and `tests/ssh.rs`.

`SshConfig.proxy: Option<ProxyTarget>` applies to the first hop. That hop uses `client::connect_stream` over `proxy::connect`. The app resolves the proxy password from the secret store.

- [ ] **Tests:** `ssh_through_socks5_proxy` and `ssh_proxy_failure_names_proxy`. **Commit** `feat(ssh): connect through proxies`.

### Task 4: Telnet

**Files:** `crates/facterm-transports/src/telnet/{mod.rs, proto.rs}` and `tests/telnet.rs` (in-process Telnet server).

**Produces:**
- `proto::Telnet::new(cfg)`.
- `feed(&mut self, bytes) -> (Vec<u8> /*data*/, Vec<u8> /*replies*/)`.
- `encode_input(&self, bytes) -> Vec<u8>`: escapes 0xFF, and maps CR according to the newline mode while ECHO is not remote... always CR LF or CR NUL for a typed Enter.
- `naws(cols, rows) -> Vec<u8>`.
- `TelnetTransport::new(TelnetConfig{host, port, newline, keepalive, connect_timeout, proxy})`.
- Behaviour:
  - Accept WILL ECHO, WILL SGA and WILL BINARY.
  - DO NAWS is answered with WILL NAWS, then the size.
  - DO TTYPE plus SB TTYPE SEND is answered with `XTERM-256COLOR`.
  - DO BINARY is answered with WILL BINARY.
  - Refuse others with DONT/WONT.
  - Never answer a request already agreed (RFC 1143 loop guard).
  - `Control::Break` sends IAC BRK.

- [ ] **Tests:**
  - Unit:
    - `plain_data_passes`
    - `iac_iac_is_ff`
    - `split_sequences_byte_by_byte`
    - `negotiation_replies`
    - `no_reply_loops`
    - `ttype_subneg`
    - `naws_bytes_escape_255`
    - `input_ff_escaped`
    - `cr_nul_mode`
  - Integration:
    - `telnet_echo_session`
    - `resize_sends_naws`
    - `break_sends_iac_brk`
    - `remote_close_ends`
    - `unreachable_times_out`
    - `telnet_through_socks5`
- [ ] **Commit** `feat(telnet): RFC 854 client with option negotiation`.

### Task 5: Serial

**Files:** `crates/facterm-transports/src/serial.rs` and `tests/serial.rs`. On Unix the tests use `serialport::TTYPort::pair()`; on Windows they print a skip notice.

**Produces:**
- `list_ports() -> Vec<PortInfo{name, description}>`, sorted by `port_rank` per OS.
- `port_rank(name) -> (u8, String)`.
- `open_error_message(port, io::ErrorKind) -> String`, which explains `dialout` on Linux.
- `SerialTransport::new(SerialConfig{port, baud, data_bits, stop_bits, parity, flow})`.
- Behaviour:
  - Reads run on a thread with a 100 ms timeout.
  - Writes are queued, as for the PTY.
  - `Break` holds `set_break` for 250 ms, then calls `clear_break`.
  - A read error other than a timeout gives `Exited{error: "Serial port <name> disconnected."}`.

- [ ] **Tests:**
  - Unit: `rank_orders_cu_before_tty_and_usb_first`, `permission_message_mentions_dialout`.
  - Integration (Unix):
    - `serial_roundtrip_over_pty_pair`
    - `settings_apply` (baud 115200)
    - `unplug_reports_disconnected`
    - `missing_port_is_clear_error`
- [ ] **Commit** `feat(serial): serial console transport`.

### Task 6: TFTP server crate

**Files:** `crates/facterm-tftp/{Cargo.toml, src/lib.rs, src/packet.rs, src/server.rs}` and `tests/tftp.rs`, with a minimal test client.

**Produces:**
- `packet::{Packet, encode, decode, Opts{blksize, tsize, timeout, windowsize}}`.
- `server::Server::start(ServerConfig{root, bind: SocketAddr, allow_write: bool}) -> Result<ServerHandle, String>`.
- `ServerHandle::stop()`, `local_addr()` and `events() -> broadcast::Receiver<TftpEvent{id, peer, file, write: bool, bytes, total: Option<u64>, state: Active | Done | Error(String)}>`.
- `safe_path(root, name) -> Option<PathBuf>`.
- Behaviour:
  - Each transfer gets its own ephemeral socket.
  - Option negotiation (OACK) clamps blksize to 8–65464, timeout to 1–255 s and windowsize to 1–64.
  - 5 retransmits, then the transfer gives up.
  - A bind error message explains elevated rights for ports below 1024 on Unix.

- [ ] **Tests:**
  - Codec: `codec_roundtrip_each_packet`, `decode_rejects_garbage`.
  - Paths: `safe_path_refuses_escapes` (every Review Focus case).
  - Transfers:
    - `read_small_and_exact_multiple_of_blksize`
    - `read_with_blksize_tsize_windowsize`
    - `write_when_allowed`
    - `write_refused_when_disabled`
    - `traversal_refused_over_the_wire`
    - `missing_file_error_1`
    - `client_vanishes_slot_freed`
    - `bind_in_use_is_error`
- [ ] **Commit** `feat(tftp): TFTP server with option negotiation`.

### Task 7: App, sessions

**Files:** `connect.rs`, `ui/session_dialog.rs`, `app.rs`, `ui/panes.rs`, `ui/statusbar.rs`, `ui/sidebar.rs` and `settings.rs`.

- **Session dialog types:** SSH, Telnet, Serial, Local shell.
  - Telnet fields: host, port, Return-sends, keepalive.
  - Serial fields: a port combo (detected ports plus "Choose when connecting", with a Refresh button), baud (with Custom…), data bits, stop bits, parity, flow.
  - "Proxy" section for SSH and Telnet: None, SOCKS4, SOCKS5, HTTP or Command; host, port, user, password; the command with a `%host %port %user` hint.
- **Serial with port `None`:** connecting opens a port picker modal first. Cancel leaves the pane idle.
- **Pane context menu:** "Send BREAK" for Telnet and Serial sessions.
- **Status bar:** `TELNET · real connection`, and `SERIAL · <port> <baud> <8N1>`.
- **Sidebar badge:** the host for Telnet, the port name for Serial.

- [ ] **Tests:**
  - `form_validation_telnet_serial_proxy`
  - `serial_summary_8n1`
  - `transport_for_telnet_and_serial`
  - `proxy_password_from_secrets`
- [ ] **Smoke run:** a Telnet session to an in-process server.
- [ ] **Commit** `feat(app): telnet, serial and proxy sessions`.

### Task 8: App, TFTP window

**Files:** `ui/tftp.rs`, `app.rs` and `settings.rs`.

- **Toolbar:** a "TFTP" button. It is shown highlighted while the server runs.
- **TFTP window:**
  - root folder (Browse…), bind address (default `0.0.0.0`), port (default 69), "Allow uploads (writes)", and Start/Stop;
  - the URL hint `tftp://<first LAN IP>/`;
  - a log of the last 50 transfers with progress and the result.
- **Bind errors:** a bind error shows in the window and as a notice. Ports below 1024 on macOS and Linux show "needs administrator rights — use 6969".
- **Persistence:** settings `tftp: TftpPrefs{root, bind, port, allow_write}`. The server is never auto-started.
- **Status bar:** shows `TFTP :69`.

- [ ] **Tests:** `tftp_prefs_defaults_and_roundtrip`, `low_port_hint_unix_only`.
- [ ] **Smoke run:** start on 6969, then fetch a file with the test client.
- [ ] **Commit** `feat(app): TFTP server window`.
