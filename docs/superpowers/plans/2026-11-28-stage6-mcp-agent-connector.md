# Stage 6: MCP agent connector Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** An AI agent connected over MCP can read and drive only the workspaces the owner shares, within each workspace's access level (Off / Read-only / Approve each command / Full control). Every agent action is logged, and one click disconnects all agents.

**Architecture:**
- **New crate `facterm-mcp`:**
  - `gate`: pure access decisions, approval queue, audit log;
  - `bridge`: the request/reply protocol between the MCP server (tokio) and the app (UI thread);
  - `server`: rmcp tools over Streamable HTTP on `127.0.0.1` behind a bearer token;
  - `shim`: the stdio ⇄ Streamable HTTP forwarder used by `facterm mcp`.
- **The app:**
  - owns the state;
  - answers bridge requests once per frame (and on wake-up);
  - draws approval banners, the global queue, the "agent active" marker, the Agent activity window, the kill switch and Settings → Agent connector.
- **Agent input** reaches panes through the existing router with `Source::Agent`. It is never fanned out by MultiExec.

**Tech Stack:**
- `rmcp` 3 (`server`, `macros`, `transport-streamable-http-server`).
- `hyper` 1 and `hyper-util` (HTTP/1.1 server on localhost; no TLS).
- `ureq` 3 (already a dependency) for the shim.
- `rand` for the token.

**Spec:**
- `docs/superpowers/specs/2026-11-27-facterm-rust-rewrite-design.md`: "Agent connector (MCP)", Goal 12, and "Decisions settled → Input sources" and "Session ownership and hidden workspaces".
- Anti-goal: no path by which an agent sends bytes beyond the chosen control level.

## Global Constraints

- **Visibility:** an agent sees only workspaces whose level is not Off. New workspaces default to Off.
  - A hidden workspace that is shared keeps working; only the level matters, never which workspace is visible.
- **Levels:**
  - **Read-only:** `list_*`, `read_output` and `wait_for` only.
  - **Approve:** as Read-only, plus `send_input`, `run_command` and `open_session`, each after an Allow in the pane's banner. "Allow all for 10 minutes" applies per workspace. Requests time out after Settings → Agent connector → approval timeout (default 5 min) and count as denied.
  - **Full control:** sent at once. The pane shows a persistent "AGENT" chip.
- **The level is checked twice:** when the request arrives and again at the moment of sending. A level lowered, or a pane closed, while a request waits means denied.
- **Output read by agents** is redacted (the same `redact` as the AI panel) unless the workspace's "Send raw output to agents" toggle is on (default off).
- **Server:**
  - binds `127.0.0.1` only;
  - requires `Authorization: Bearer <token>`, compared in constant time;
  - rejects requests with a non-local `Origin` header (DNS-rebinding guard);
  - caps request bodies at 1 MiB.
- **Token:** 32 random bytes, hex, generated on first run.
  - Stored in `agent-token` in the data dir (mode 0600 on Unix).
  - Shown, copyable and regenerable in Settings.
  - Regenerating disconnects current agents.
- **Endpoint file:** while the connector runs, the app writes `agent-endpoint.json` (`{"url": "...", "token": "..."}`, 0600) and removes it on exit or when the connector is turned off. The shim reads it.
- **Off by default:** the connector stays off until enabled in Settings, and it is never on when no workspace is shared.
- **Kill switch:** "Disconnect agents" in the status bar.
  - It stops the server, denies all pending requests and turns the connector off.
  - It does not change workspace levels.
- **Audit:** every tool call adds an entry `{time (UTC), tool, workspace, pane, text, decision}`.
  - The text is truncated to 500 chars.
  - The log keeps the last 2 000 entries in memory and is shown in the Agent activity window.
- **The approval banner** shows the exact text with control characters made visible (`\r`, `\n`, `\x1b` as escapes) and whether Enter is added.

## Review Focus

1. **A web page in the user's browser posting to the local port.** It gets 401 or 403, and no tool runs. Test: no token, wrong token, and a foreign `Origin` header.
2. **A request pending while its workspace's level is lowered to Read-only or Off, its pane is closed, or the kill switch is hit.** The request is denied and nothing is sent. Test at the gate and app-bridge level.
3. **An agent sending escape sequences or very long text.** The banner shows them escaped, nothing panics, and large input is chunked through the normal pane input. Test the escaping helper.
4. **`wait_for` / `run_command` with a pathological regex or a pane that never prints.** The call returns within its timeout (capped at 300 s). The `regex` crate is linear time. Test with a short timeout.
5. **The shim when the app is not running, the endpoint file is stale, or the token is wrong.** The agent receives a JSON-RPC error with a clear message, and the shim exits cleanly. Test all three.

---

### Task 1: Access gate, approvals and audit (pure)

**Files:** `crates/facterm-mcp/{Cargo.toml, src/lib.rs, src/gate.rs}`; workspace `Cargo.toml`; `facterm-core/src/workspace.rs` gains `agent_raw: bool` (serde default false).

**Produces:**
- `Tool{ListWorkspaces, ListPanes, ReadOutput, WaitFor, SendInput, RunCommand, OpenSession, TftpStatus}`.
- `Decision{Allow, Deny(String), Ask}`.
- `decide(level: AgentAccess, tool: Tool) -> Decision`: Off denies everything; Read-only allows reads and denies writes; Approve asks for writes; Full allows all.
- `Approvals`:
  - `request(ws, pane, tool, text, now) -> u64` and `allow(id, now)`, `allow_all(id, now)`, `deny(id)`;
  - `expire(now) -> Vec<u64>` and `pending()`;
  - `auto_allowed(ws, now) -> bool` (the 10-minute window);
  - `clear() -> Vec<u64>` (kill switch).
- `AuditLog::push(entry)` and `entries()`, capped at 2 000; text capped at 500 chars.
- `escape_for_banner(&str) -> String`.

- [ ] **Tests:**
  - `every_level_every_tool` (table over 4×8)
  - `approval_allow_deny_expire`
  - `allow_all_window_per_workspace`
  - `kill_switch_clears_pending`
  - `audit_caps`
  - `banner_escapes_controls`
- [ ] **Commit** `feat(mcp): access gate, approvals and audit`.

### Task 2: Bridge and tool logic

**Files:** `crates/facterm-mcp/src/bridge.rs`, `src/tools.rs`.

**Produces:**
- `AppRequest`:
  - `Workspaces`;
  - `Panes{ws: Option<u64>}`;
  - `Output{pane, lines: Option<usize>}`, where `None` means the visible screen;
  - `Send{pane, bytes, tool, text}`;
  - `Open{ws, profile}`;
  - `Tftp`.
- Each request is paired with a `oneshot::Sender<Result<Value, String>>`.
- `Bridge{tx: mpsc::Sender<(AppRequest, Reply)>, wake: Arc<dyn Fn() + Send + Sync>}` and `Bridge::call(req).await`.
- `tools::wait_for(bridge, pane, regex, timeout)` polls `Output` every 200 ms. The regex is compiled with a size limit, and the timeout is capped at 300 s.
- `tools::run_command(bridge, pane, line, timeout)`:
  1. sends `line + "\r"`;
  2. waits for a prompt-looking last line (`[>#$%]\s*$`) after new output, or for the timeout;
  3. returns the new output.

- [ ] **Tests (fake app loop answering the bridge):**
  - `wait_for_matches_and_times_out`
  - `run_command_returns_new_output`
  - `bad_regex_is_error`
  - `closed_app_is_error`
- [ ] **Commit** `feat(mcp): app bridge and tool logic`.

### Task 3: MCP server over Streamable HTTP

**Files:** `crates/facterm-mcp/src/server.rs`.

**Produces:**
- `Server::start(bridge, token, port: Option<u16>) -> Result<ServerHandle, String>`:
  - binds `127.0.0.1:<port or 0>`;
  - `ServerHandle{addr, stop()}`.
- Tools via the rmcp macros, with schemars argument structs:
  - `list_workspaces{}`
  - `list_panes{workspace_id?}`
  - `read_output{pane_id, lines?}`
  - `wait_for{pane_id, pattern, timeout_secs?}`
  - `send_input{pane_id, text}`
  - `run_command{pane_id, command, timeout_secs?}`
  - `open_session{workspace_id, session_name}`
  - `tftp_status{}`
- Auth layer:
  - 401 when the bearer is missing or wrong (constant-time compare);
  - 403 when `Origin` is not absent / `null` / localhost;
  - 413 above 1 MiB.
- rmcp 3.12 notes:
  - `StreamableHttpService::new(factory, Arc<LocalSessionManager>, StreamableHttpServerConfig{json_response: true, allowed_hosts: [127.0.0.1, localhost], allowed_origins: [] , ..})` is a tower service; serve it with hyper-util per connection.
  - rmcp's host/origin checks are the DNS-rebinding guard; the bearer check wraps the service.

- [ ] **Tests (real HTTP on 127.0.0.1 with a fake app):**
  - `rejects_missing_and_wrong_token`
  - `rejects_foreign_origin`
  - `initialize_list_and_call`
  - `stop_closes_port`
- [ ] **Commit** `feat(mcp): Streamable HTTP server with bearer auth`.

### Task 4: `facterm mcp` stdio shim

**Files:** `crates/facterm-mcp/src/shim.rs`; `crates/facterm/src/main.rs` (the `mcp` argument runs the shim before any GUI starts).

**Produces:** `shim::run(stdin: impl BufRead, stdout: impl Write, endpoint: Result<Endpoint, String>) -> i32`.
- For each JSON-RPC line, it POSTs to the endpoint with `Accept: application/json, text/event-stream`, the bearer token, and `Mcp-Session-Id` once known.
- It writes every JSON-RPC message from a JSON or SSE response as one line.
- Unreachable app, a missing endpoint file or a 401: requests get a JSON-RPC error with a clear message, e.g. "facterm is not running, or its agent connector is off. Start facterm and enable Settings → Agent connector."
- `Endpoint::load(data_dir)`.

- [ ] **Tests:**
  - `shim_end_to_end` (shim → server → fake app)
  - `shim_reports_app_not_running`
  - `shim_reports_bad_token`
- [ ] **Commit** `feat: facterm mcp stdio shim`.

### Task 5: App integration

**Files:** `crates/facterm/src/agent.rs` (state: server handle, approvals, audit, request handling), `ui/agent.rs` (banner, activity window, queue), `ui/settings.rs`, `ui/statusbar.rs`, `ui/tabbar.rs` (workspace menu: Agent access ▸ level and "Send raw output to agents"), `ui/panes.rs` (AGENT chip and banner slot), `app.rs` and `settings.rs` (`AgentPrefs{enabled, port: Option<u16>, approval_timeout_secs: 300}`).

- **Bridge requests** are answered each frame: the app's waker calls `request_repaint`.
- **`Send`:**
  1. Run `decide` with the pane's workspace level.
  2. Allow: input goes through the router with `Source::Agent`.
  3. Ask: an approval appears in the pane's banner and in the queue, unless the workspace's allow-all window is active.
  4. The level is re-checked at Allow.
- **Global queue:**
  - a status-bar badge "N agent requests" opens the queue window;
  - a badge on the workspace switcher;
  - `ViewportCommand::RequestUserAttention` when the window is unfocused.
- **Settings → Agent connector:**
  - enable;
  - endpoint URL;
  - token (Show, Copy, Regenerate);
  - approval timeout;
  - snippets for Claude Code (`claude mcp add facterm -- <exe> mcp`), Cursor/JSON (`{"command": "<exe>", "args": ["mcp"]}`) and HTTP clients (URL + header).
- **Status bar:** "Agents: N connected · Disconnect agents".

- [ ] **Tests:**
  - `send_respects_level_and_rechecks_at_allow` (pure helper `AgentState::on_request` with fake panes)
  - `agent_input_never_fans_out`
  - `endpoint_file_written_and_removed`
  - `snippets_use_current_exe`
- [ ] **Commit** `feat(app): agent connector UI, approvals and kill switch`.

### Task 6: End-to-end

**Files:** `crates/facterm-mcp/tests/e2e.rs`.

- Shim → server → a fake app loop that uses `gate` and a recording pane, for each level:
  - Off: the workspace is invisible;
  - Read-only: reads work, `send_input` is denied;
  - Approve: the request waits, then Allow sends exactly the text, and Deny sends nothing;
  - Full: sent at once.
- Kill switch mid-wait → denied.

- [ ] **Tests:** `e2e_each_level` and `e2e_kill_switch`.
- [ ] **Commit** `test(mcp): end-to-end over the shim for each level`.
