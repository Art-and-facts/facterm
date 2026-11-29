//! The app side of the agent connector: answers bridge requests with the
//! access gate, holds requests waiting for approval, and keeps the audit
//! log. The app implements [`Host`]; everything here is testable without UI.

use facterm_core::workspace::AgentAccess;
use facterm_mcp::bridge::{AppRequest, Reply};
use facterm_mcp::gate::{Approvals, AuditEntry, AuditLog, Decision, Tool, decide};
use serde_json::{Value, json};
use std::collections::HashMap;

pub struct WsInfo {
    pub id: u64,
    pub name: String,
    pub level: AgentAccess,
    pub raw: bool,
}

pub struct PaneInfo {
    pub id: u64,
    pub workspace: u64,
    pub session: String,
    pub kind: &'static str,
    pub state: &'static str,
}

/// What the agent core needs from the app.
pub trait Host {
    fn workspaces(&self) -> Vec<WsInfo>;
    fn panes(&self) -> Vec<PaneInfo>;
    /// Last `lines` lines (scrollback + screen), or the screen.
    fn output(&self, pane: u64, lines: Option<usize>) -> Option<String>;
    /// Agent input: to this pane only (never MultiExec). Fails when the
    /// pane is not connected, so the agent is not told it was sent.
    fn send(&mut self, pane: u64, bytes: &[u8]) -> Result<(), String>;
    /// Open a saved session in a workspace; returns the new pane.
    fn open(&mut self, workspace: u64, session: &str) -> Result<u64, String>;
    fn tftp(&self) -> Value;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Allow,
    AllowAll,
    Deny,
}

enum Action {
    Send { pane: u64, bytes: Vec<u8> },
    Open { session: String },
}

struct Waiting {
    reply: Reply,
    action: Action,
    tool: Tool,
    text: String,
    workspace: u64,
}

pub const DENIED: &str = "The user denied this request in facterm. Nothing was sent.";
pub const TIMED_OUT: &str = "No answer in facterm in time. Nothing was sent.";
pub const DISCONNECTED: &str = "Agents were disconnected in facterm. Nothing was sent.";
pub const ACCESS_CHANGED: &str =
    "The workspace's agent access changed before approval. Nothing was sent.";
const NOT_SHARED: &str = "That workspace is not shared with agents.";
const NO_PANE: &str = "No such pane in a shared workspace.";
/// Requests that may wait for approval in one workspace.
pub const MAX_WAITING: usize = 16;
/// Largest input one call may send.
pub const MAX_INPUT: usize = 64 * 1024;

pub fn not_connected(state: &str) -> String {
    format!("The pane is not connected (state: {state}). Nothing was sent.")
}

pub struct AgentCore {
    pub approvals: Approvals,
    pub audit: AuditLog,
    waiting: HashMap<u64, Waiting>,
    /// Set when a request starts waiting (for the attention request).
    pub new_request: bool,
}

fn level_name(l: AgentAccess) -> &'static str {
    match l {
        AgentAccess::Off => "off",
        AgentAccess::ReadOnly => "read_only",
        AgentAccess::Approve => "approve",
        AgentAccess::Full => "full",
    }
}

impl AgentCore {
    pub fn new(timeout_ms: i64) -> AgentCore {
        AgentCore {
            approvals: Approvals::new(timeout_ms),
            audit: AuditLog::default(),
            waiting: HashMap::new(),
            new_request: false,
        }
    }

    fn log(
        &mut self,
        now: i64,
        tool: Tool,
        ws: Option<u64>,
        pane: Option<u64>,
        text: &str,
        decision: &str,
    ) {
        // Polling (wait_for, run_command) reads a pane every 200 ms: keep one
        // entry per burst instead of flooding the log.
        if tool == Tool::ReadOutput
            && let Some(last) = self.audit.entries().back()
            && last.tool == tool
            && last.pane == pane
            && last.decision == decision
            && now - last.time_ms < 5_000
        {
            return;
        }
        self.audit
            .push(AuditEntry::new(now, tool, ws, pane, text, decision));
    }

    /// The level of a pane's workspace (`None` if the pane is gone).
    fn pane_level(host: &dyn Host, pane: u64) -> Option<(u64, AgentAccess, bool)> {
        let ws = host.panes().into_iter().find(|p| p.id == pane)?.workspace;
        host.workspaces()
            .into_iter()
            .find(|w| w.id == ws)
            .map(|w| (w.id, w.level, w.raw))
    }

    fn ws_level(host: &dyn Host, ws: u64) -> AgentAccess {
        host.workspaces()
            .into_iter()
            .find(|w| w.id == ws)
            .map_or(AgentAccess::Off, |w| w.level)
    }
}

impl AgentCore {
    /// Answer `req`, or keep it waiting for the user's approval.
    pub fn handle(&mut self, host: &mut dyn Host, req: AppRequest, reply: Reply, now: i64) {
        let answer = |reply: Reply, r: Result<Value, String>| {
            let _ = reply.send(r);
        };
        match req {
            AppRequest::Workspaces => {
                let v: Vec<Value> = host
                    .workspaces()
                    .into_iter()
                    .filter(|w| w.level != AgentAccess::Off)
                    .map(|w| json!({"id": w.id, "name": w.name, "access": level_name(w.level), "raw_output": w.raw}))
                    .collect();
                self.log(now, Tool::ListWorkspaces, None, None, "", "ok");
                answer(reply, Ok(Value::Array(v)));
            }
            AppRequest::Panes { workspace } => {
                if let Some(ws) = workspace
                    && Self::ws_level(host, ws) == AgentAccess::Off
                {
                    self.log(now, Tool::ListPanes, Some(ws), None, "", "denied");
                    return answer(reply, Err(NOT_SHARED.into()));
                }
                let shared: Vec<u64> = host
                    .workspaces()
                    .into_iter()
                    .filter(|w| w.level != AgentAccess::Off)
                    .map(|w| w.id)
                    .collect();
                let v: Vec<Value> = host
                    .panes()
                    .into_iter()
                    .filter(|p| shared.contains(&p.workspace) && workspace.is_none_or(|w| w == p.workspace))
                    .map(|p| json!({"pane_id": p.id, "workspace_id": p.workspace, "session": p.session, "type": p.kind, "state": p.state}))
                    .collect();
                self.log(now, Tool::ListPanes, workspace, None, "", "ok");
                answer(reply, Ok(Value::Array(v)));
            }
            AppRequest::Output { pane, lines } => {
                let Some((ws, level, raw)) = Self::pane_level(host, pane) else {
                    return answer(reply, Err(NO_PANE.into()));
                };
                if let Decision::Deny(m) = decide(level, Tool::ReadOutput) {
                    self.log(now, Tool::ReadOutput, Some(ws), Some(pane), "", "denied");
                    return answer(reply, Err(m));
                }
                let text = host.output(pane, lines).unwrap_or_default();
                let text = if raw {
                    text
                } else {
                    facterm_core::redact::redact(&text)
                };
                self.log(now, Tool::ReadOutput, Some(ws), Some(pane), "", "ok");
                answer(reply, Ok(json!({"text": text})));
            }
            AppRequest::Send {
                pane,
                bytes,
                tool,
                text,
            } => {
                if bytes.len() > MAX_INPUT {
                    self.log(now, tool, None, Some(pane), &text, "denied (too long)");
                    return answer(
                        reply,
                        Err(
                            "Input is too long (at most 64 KiB per call); send it in parts.".into(),
                        ),
                    );
                }
                let Some((ws, level, _)) = Self::pane_level(host, pane) else {
                    self.log(now, tool, None, Some(pane), &text, "denied (no such pane)");
                    return answer(reply, Err(NO_PANE.into()));
                };
                match decide(level, tool) {
                    Decision::Deny(m) => {
                        self.log(now, tool, Some(ws), Some(pane), &text, "denied");
                        answer(reply, Err(m));
                    }
                    Decision::Ask if !self.approvals.auto_allowed(ws, now) => {
                        if self
                            .approvals
                            .pending()
                            .iter()
                            .filter(|p| p.workspace == ws)
                            .count()
                            >= MAX_WAITING
                        {
                            self.log(
                                now,
                                tool,
                                Some(ws),
                                Some(pane),
                                &text,
                                "denied (too many waiting)",
                            );
                            return answer(
                                reply,
                                Err(
                                    "Too many requests are waiting for approval in this workspace."
                                        .into(),
                                ),
                            );
                        }
                        let id = self.approvals.request(ws, pane, tool, &text, now);
                        self.waiting.insert(
                            id,
                            Waiting {
                                reply,
                                action: Action::Send { pane, bytes },
                                tool,
                                text: text.clone(),
                                workspace: ws,
                            },
                        );
                        self.new_request = true;
                        self.log(
                            now,
                            tool,
                            Some(ws),
                            Some(pane),
                            &text,
                            "waiting for approval",
                        );
                    }
                    _ => match host.send(pane, &bytes) {
                        Ok(()) => {
                            let how = if level == AgentAccess::Full {
                                "sent"
                            } else {
                                "sent (allowed for 10 min)"
                            };
                            self.log(now, tool, Some(ws), Some(pane), &text, how);
                            answer(reply, Ok(json!({"sent": true})));
                        }
                        Err(e) => {
                            self.log(
                                now,
                                tool,
                                Some(ws),
                                Some(pane),
                                &text,
                                "not sent (pane not connected)",
                            );
                            answer(reply, Err(e));
                        }
                    },
                }
            }
            AppRequest::Open { workspace, session } => {
                let level = Self::ws_level(host, workspace);
                match decide(level, Tool::OpenSession) {
                    Decision::Deny(m) => {
                        self.log(
                            now,
                            Tool::OpenSession,
                            Some(workspace),
                            None,
                            &session,
                            "denied",
                        );
                        answer(reply, Err(m));
                    }
                    Decision::Ask if !self.approvals.auto_allowed(workspace, now) => {
                        let id =
                            self.approvals
                                .request(workspace, 0, Tool::OpenSession, &session, now);
                        self.waiting.insert(
                            id,
                            Waiting {
                                reply,
                                action: Action::Open {
                                    session: session.clone(),
                                },
                                tool: Tool::OpenSession,
                                text: session.clone(),
                                workspace,
                            },
                        );
                        self.new_request = true;
                        self.log(
                            now,
                            Tool::OpenSession,
                            Some(workspace),
                            None,
                            &session,
                            "waiting for approval",
                        );
                    }
                    _ => {
                        let r = host
                            .open(workspace, &session)
                            .map(|p| json!({"pane_id": p}));
                        self.log(
                            now,
                            Tool::OpenSession,
                            Some(workspace),
                            None,
                            &session,
                            if r.is_ok() { "opened" } else { "failed" },
                        );
                        answer(reply, r);
                    }
                }
            }
            AppRequest::Tftp => {
                if host
                    .workspaces()
                    .iter()
                    .all(|w| w.level == AgentAccess::Off)
                {
                    return answer(reply, Err(NOT_SHARED.into()));
                }
                self.log(now, Tool::TftpStatus, None, None, "", "ok");
                answer(reply, Ok(host.tftp()));
            }
        }
    }

    /// The user answered a waiting request. The level is checked again.
    pub fn answer(&mut self, host: &mut dyn Host, id: u64, choice: Choice, now: i64) {
        let taken = match choice {
            Choice::Deny => self.approvals.deny(id),
            Choice::Allow => self.approvals.allow(id, now),
            Choice::AllowAll => self.approvals.allow_all(id, now),
        };
        let (Some(_), Some(w)) = (taken, self.waiting.remove(&id)) else {
            return;
        };
        let pane = match &w.action {
            Action::Send { pane, .. } => Some(*pane),
            Action::Open { .. } => None,
        };
        if choice == Choice::Deny {
            self.log(
                now,
                w.tool,
                Some(w.workspace),
                pane,
                &w.text,
                "denied by user",
            );
            let _ = w.reply.send(Err(DENIED.into()));
            return;
        }
        // Re-check: the level (and the pane) must still allow it.
        let level = match pane {
            Some(p) => match Self::pane_level(host, p) {
                Some((ws, level, _)) if ws == w.workspace => level,
                _ => AgentAccess::Off,
            },
            None => Self::ws_level(host, w.workspace),
        };
        if matches!(decide(level, w.tool), Decision::Deny(_)) {
            self.approvals.revoke_workspace(w.workspace);
            self.log(
                now,
                w.tool,
                Some(w.workspace),
                pane,
                &w.text,
                "denied (access changed)",
            );
            let _ = w.reply.send(Err(ACCESS_CHANGED.into()));
            return;
        }
        let r = match w.action {
            Action::Send { pane, bytes } => host.send(pane, &bytes).map(|()| json!({"sent": true})),
            Action::Open { session } => host
                .open(w.workspace, &session)
                .map(|p| json!({"pane_id": p})),
        };
        self.log(
            now,
            w.tool,
            Some(w.workspace),
            pane,
            &w.text,
            match (&r, choice) {
                (Err(_), _) => "allowed, but not sent",
                (Ok(_), Choice::AllowAll) => "allowed (all for 10 min)",
                _ => "allowed",
            },
        );
        let _ = w.reply.send(r);
    }

    /// Deny waiting requests whose pane closed or whose workspace stopped
    /// allowing writes.
    pub fn prune(&mut self, host: &dyn Host, now: i64) {
        let gone: Vec<u64> = self
            .waiting
            .iter()
            .filter(|(_, w)| {
                let level = match &w.action {
                    Action::Send { pane, .. } => match Self::pane_level(host, *pane) {
                        Some((ws, l, _)) if ws == w.workspace => l,
                        _ => AgentAccess::Off,
                    },
                    Action::Open { .. } => Self::ws_level(host, w.workspace),
                };
                matches!(decide(level, w.tool), Decision::Deny(_))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.approvals.deny(id);
            if let Some(w) = self.waiting.remove(&id) {
                self.log(
                    now,
                    w.tool,
                    Some(w.workspace),
                    None,
                    &w.text,
                    "denied (access changed)",
                );
                let _ = w.reply.send(Err(ACCESS_CHANGED.into()));
            }
        }
    }

    /// Time out old requests.
    pub fn expire(&mut self, now: i64) {
        for id in self.approvals.expire(now) {
            if let Some(w) = self.waiting.remove(&id) {
                self.log(now, w.tool, Some(w.workspace), None, &w.text, "timed out");
                let _ = w.reply.send(Err(TIMED_OUT.into()));
            }
        }
    }

    /// A workspace's level changed: end its allow-all window and deny what
    /// waits there if writes are no longer possible.
    pub fn level_changed(&mut self, workspace: u64, level: AgentAccess, now: i64) {
        self.approvals.revoke_workspace(workspace);
        if matches!(level, AgentAccess::Off | AgentAccess::ReadOnly) {
            let ids: Vec<u64> = self
                .approvals
                .pending()
                .iter()
                .filter(|p| p.workspace == workspace)
                .map(|p| p.id)
                .collect();
            for id in ids {
                self.approvals.deny(id);
                if let Some(w) = self.waiting.remove(&id) {
                    self.log(
                        now,
                        w.tool,
                        Some(workspace),
                        None,
                        &w.text,
                        "denied (access changed)",
                    );
                    let _ = w.reply.send(Err(ACCESS_CHANGED.into()));
                }
            }
        }
    }

    /// Kill switch: deny everything waiting.
    pub fn kill(&mut self, now: i64) {
        self.approvals.clear();
        for (_, w) in self.waiting.drain() {
            self.audit.push(AuditEntry::new(
                now,
                w.tool,
                Some(w.workspace),
                None,
                &w.text,
                "denied (agents disconnected)",
            ));
            let _ = w.reply.send(Err(DISCONNECTED.into()));
        }
    }
}

// ---- runtime: token, server, endpoint file -------------------------------

/// Default port; another is picked when it is taken.
pub const DEFAULT_PORT: u16 = 39127;
pub const TOKEN_FILE: &str = "agent-token";

fn write_private(path: &std::path::Path, data: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(data.as_bytes())
}

fn new_token() -> String {
    use rand::RngExt;
    let bytes: [u8; 32] = rand::rng().random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The token in `dir`, created on first use.
pub fn load_or_create_token(dir: &std::path::Path) -> String {
    let path = dir.join(TOKEN_FILE);
    if let Ok(t) = std::fs::read_to_string(&path)
        && t.trim().len() >= 32
    {
        return t.trim().to_string();
    }
    let t = new_token();
    let _ = std::fs::create_dir_all(dir);
    let _ = write_private(&path, &t);
    t
}

/// Copy-paste setup for common agents.
/// The command an agent runs: `facterm mcp`, except on Windows, where the
/// GUI exe cannot serve stdio and the console `facterm-mcp.exe` next to it
/// is used.
pub fn mcp_launch(exe: &str, windows: bool) -> (String, Vec<String>) {
    if windows {
        let dir = exe.rfind(['\\', '/']).map(|i| &exe[..=i]).unwrap_or("");
        (format!("{dir}facterm-mcp.exe"), vec![])
    } else {
        (exe.to_string(), vec!["mcp".to_string()])
    }
}

/// Copy-paste setup for common agents.
pub fn snippets(exe: &str, url: &str, token: &str) -> Vec<(&'static str, String)> {
    snippets_for(exe, url, token, cfg!(windows))
}

pub fn snippets_for(
    exe: &str,
    url: &str,
    token: &str,
    windows: bool,
) -> Vec<(&'static str, String)> {
    let (cmd, args) = mcp_launch(exe, windows);
    let quoted = if cmd.contains(' ') {
        format!("\"{cmd}\"")
    } else {
        cmd.clone()
    };
    let line: String = std::iter::once(quoted)
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ");
    vec![
        ("Claude Code", format!("claude mcp add facterm -- {line}")),
        (
            "Cursor / JSON config",
            serde_json::to_string_pretty(
                &json!({"mcpServers": {"facterm": {"command": cmd, "args": args}}}),
            )
            .unwrap_or_default(),
        ),
        (
            "HTTP clients",
            format!("URL: {url}\nHeader: Authorization: Bearer {token}"),
        ),
    ]
}

pub struct AgentRuntime {
    pub core: AgentCore,
    pub token: String,
    pub error: Option<String>,
    pub activity_open: bool,
    pub queue_open: bool,
    dir: std::path::PathBuf,
    server: Option<facterm_mcp::server::ServerHandle>,
    rx: Option<tokio::sync::mpsc::Receiver<(AppRequest, Reply)>>,
}

impl AgentRuntime {
    pub fn new(dir: &std::path::Path, timeout_secs: u32) -> AgentRuntime {
        AgentRuntime {
            core: AgentCore::new(i64::from(timeout_secs) * 1000),
            token: load_or_create_token(dir),
            error: None,
            activity_open: false,
            queue_open: false,
            dir: dir.to_path_buf(),
            server: None,
            rx: None,
        }
    }

    pub fn url(&self) -> Option<String> {
        self.server.as_ref().map(|s| s.url())
    }

    pub fn running(&self) -> bool {
        self.server.is_some()
    }

    /// Start or stop to match `want`.
    pub fn sync(
        &mut self,
        want: bool,
        port: Option<u16>,
        rt: &tokio::runtime::Handle,
        wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    ) {
        if want == self.running() {
            return;
        }
        if !want {
            self.stop();
            return;
        }
        let (bridge, rx) = facterm_mcp::bridge::channel(wake);
        let first = port.unwrap_or(DEFAULT_PORT);
        let started = rt
            .block_on(facterm_mcp::server::start(
                bridge.clone(),
                self.token.clone(),
                first,
            ))
            .or_else(|_| rt.block_on(facterm_mcp::server::start(bridge, self.token.clone(), 0)));
        match started {
            Ok(h) => {
                let ep = facterm_mcp::shim::Endpoint {
                    url: h.url(),
                    token: self.token.clone(),
                };
                if let Err(e) = ep.write(&self.dir) {
                    self.error = Some(format!(
                        "The agent connector runs, but its address could not be saved for `facterm mcp`: {e}"
                    ));
                } else {
                    self.error = None;
                }
                self.server = Some(h);
                self.rx = Some(rx);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Stop the server: agents are disconnected and waiting requests denied.
    pub fn stop(&mut self) {
        if let Some(h) = self.server.take() {
            h.stop();
        }
        self.rx = None;
        self.core.kill(crate::agent::now_ms());
        facterm_mcp::shim::Endpoint::remove(&self.dir);
    }

    /// New token; current agents must reconnect with it.
    pub fn regenerate(&mut self) {
        let t = new_token();
        let _ = write_private(&self.dir.join(TOKEN_FILE), &t);
        self.token = t;
        self.stop();
    }

    /// Answer what arrived; time out old requests.
    pub fn poll(&mut self, host: &mut dyn Host, now: i64) {
        if let Some(rx) = &mut self.rx {
            let mut batch = Vec::new();
            while let Ok(m) = rx.try_recv() {
                batch.push(m);
            }
            for (req, reply) in batch {
                self.core.handle(host, req, reply, now);
            }
        }
        self.core.prune(host, now);
        self.core.expire(now);
    }
}

impl Drop for AgentRuntime {
    fn drop(&mut self) {
        facterm_mcp::shim::Endpoint::remove(&self.dir);
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    struct Fake {
        ws: Vec<(u64, AgentAccess)>,
        panes: Vec<(u64, u64)>,
        sent: Vec<(u64, Vec<u8>)>,
        opened: Vec<(u64, String)>,
        idle: Vec<u64>,
    }

    impl Fake {
        fn new() -> Fake {
            use AgentAccess::*;
            Fake {
                ws: vec![(1, ReadOnly), (2, Approve), (3, Full), (4, Off)],
                panes: vec![(11, 1), (12, 2), (13, 3), (14, 4)],
                sent: vec![],
                opened: vec![],
                idle: vec![],
            }
        }
        fn set(&mut self, ws: u64, l: AgentAccess) {
            self.ws.iter_mut().find(|w| w.0 == ws).unwrap().1 = l;
        }
    }

    impl Host for Fake {
        fn workspaces(&self) -> Vec<WsInfo> {
            self.ws
                .iter()
                .map(|(id, l)| WsInfo {
                    id: *id,
                    name: format!("w{id}"),
                    level: *l,
                    raw: false,
                })
                .collect()
        }
        fn panes(&self) -> Vec<PaneInfo> {
            self.panes
                .iter()
                .map(|(p, w)| PaneInfo {
                    id: *p,
                    workspace: *w,
                    session: "s".into(),
                    kind: "SSH",
                    state: "connected",
                })
                .collect()
        }
        fn output(&self, _: u64, _: Option<usize>) -> Option<String> {
            Some("enable secret 5 $1$ab$HASHVALUE\nrouter#".into())
        }
        fn send(&mut self, pane: u64, bytes: &[u8]) -> Result<(), String> {
            if self.idle.contains(&pane) {
                return Err(not_connected("idle"));
            }
            self.sent.push((pane, bytes.to_vec()));
            Ok(())
        }
        fn open(&mut self, ws: u64, s: &str) -> Result<u64, String> {
            self.opened.push((ws, s.into()));
            Ok(99)
        }
        fn tftp(&self) -> Value {
            json!({"running": false})
        }
    }

    fn call(
        core: &mut AgentCore,
        h: &mut Fake,
        req: AppRequest,
        now: i64,
    ) -> oneshot::Receiver<Result<Value, String>> {
        let (tx, rx) = oneshot::channel();
        core.handle(h, req, tx, now);
        rx
    }

    fn send(pane: u64) -> AppRequest {
        AppRequest::Send {
            pane,
            bytes: b"ls\r".to_vec(),
            tool: Tool::SendInput,
            text: "ls\r".into(),
        }
    }

    #[test]
    fn send_respects_level_and_rechecks_at_allow() {
        let (mut c, mut h) = (AgentCore::new(300_000), Fake::new());
        // Read-only and Off: denied, nothing sent.
        assert!(
            call(&mut c, &mut h, send(11), 0)
                .try_recv()
                .unwrap()
                .is_err()
        );
        assert!(
            call(&mut c, &mut h, send(14), 0)
                .try_recv()
                .unwrap()
                .is_err()
        );
        // Full: sent at once.
        assert!(
            call(&mut c, &mut h, send(13), 0)
                .try_recv()
                .unwrap()
                .is_ok()
        );
        assert_eq!(h.sent, vec![(13, b"ls\r".to_vec())]);
        // Approve: waits, then Allow sends exactly the bytes.
        let mut rx = call(&mut c, &mut h, send(12), 0);
        assert!(rx.try_recv().is_err(), "waiting");
        assert!(c.new_request);
        let id = c.approvals.pending()[0].id;
        c.answer(&mut h, id, Choice::Allow, 1);
        assert!(rx.try_recv().unwrap().is_ok());
        assert_eq!(h.sent.last(), Some(&(12, b"ls\r".to_vec())));
        // Deny: nothing sent.
        let n = h.sent.len();
        let mut rx = call(&mut c, &mut h, send(12), 2);
        c.answer(&mut h, c.approvals.pending()[0].id, Choice::Deny, 3);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), DENIED);
        assert_eq!(h.sent.len(), n);
        // Level lowered while waiting: Allow re-checks and refuses.
        let mut rx = call(&mut c, &mut h, send(12), 4);
        let id = c.approvals.pending()[0].id;
        h.set(2, AgentAccess::ReadOnly);
        c.answer(&mut h, id, Choice::Allow, 5);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), ACCESS_CHANGED);
        assert_eq!(h.sent.len(), n);
        // Pane closed while waiting: refused too.
        h.set(2, AgentAccess::Approve);
        let mut rx = call(&mut c, &mut h, send(12), 6);
        let id = c.approvals.pending()[0].id;
        h.panes.retain(|p| p.0 != 12);
        c.answer(&mut h, id, Choice::Allow, 7);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), ACCESS_CHANGED);
        assert_eq!(h.sent.len(), n);
    }

    #[test]
    fn idle_pane_is_not_reported_as_sent() {
        let (mut c, mut h) = (AgentCore::new(300_000), Fake::new());
        h.idle.push(13);
        let e = call(&mut c, &mut h, send(13), 0)
            .try_recv()
            .unwrap()
            .unwrap_err();
        assert!(e.contains("not connected"), "{e}");
        assert!(
            c.audit
                .entries()
                .back()
                .unwrap()
                .decision
                .contains("not connected")
        );
        // Same after an approval.
        h.idle.push(12);
        let mut rx = call(&mut c, &mut h, send(12), 1);
        c.answer(&mut h, c.approvals.pending()[0].id, Choice::Allow, 2);
        assert!(
            rx.try_recv()
                .unwrap()
                .unwrap_err()
                .contains("not connected")
        );
        assert!(h.sent.is_empty());
    }

    #[test]
    fn waiting_requests_and_input_size_are_capped() {
        let (mut c, mut h) = (AgentCore::new(300_000), Fake::new());
        let mut keep = Vec::new();
        for i in 0..MAX_WAITING {
            keep.push(call(&mut c, &mut h, send(12), i as i64));
        }
        let e = call(&mut c, &mut h, send(12), 99)
            .try_recv()
            .unwrap()
            .unwrap_err();
        assert!(e.contains("Too many requests"), "{e}");
        let big = AppRequest::Send {
            pane: 13,
            bytes: vec![b'x'; MAX_INPUT + 1],
            tool: Tool::SendInput,
            text: "x".repeat(MAX_INPUT + 1),
        };
        assert!(
            call(&mut c, &mut h, big, 100)
                .try_recv()
                .unwrap()
                .unwrap_err()
                .contains("too long")
        );
        assert!(h.sent.is_empty());
    }

    #[test]
    fn closed_pane_denies_its_waiting_requests() {
        let (mut c, mut h) = (AgentCore::new(300_000), Fake::new());
        let mut rx = call(&mut c, &mut h, send(12), 0);
        h.panes.retain(|p| p.0 != 12);
        c.prune(&h, 1);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), ACCESS_CHANGED);
        assert!(c.approvals.pending().is_empty());
    }

    #[test]
    fn allow_all_then_expiry_and_kill() {
        let (mut c, mut h) = (AgentCore::new(1_000), Fake::new());
        let _rx = call(&mut c, &mut h, send(12), 0);
        c.answer(&mut h, c.approvals.pending()[0].id, Choice::AllowAll, 0);
        assert!(
            call(&mut c, &mut h, send(12), 10)
                .try_recv()
                .unwrap()
                .is_ok(),
            "within the window"
        );
        c.level_changed(2, AgentAccess::Approve, 20);
        let mut rx = call(&mut c, &mut h, send(12), 30);
        assert!(rx.try_recv().is_err(), "window ended with the level change");
        c.expire(2_000);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), TIMED_OUT);
        let mut rx = call(&mut c, &mut h, send(12), 3_000);
        c.kill(3_001);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), DISCONNECTED);
        assert!(c.approvals.pending().is_empty());
        let mut rx = call(&mut c, &mut h, send(12), 4_000);
        c.level_changed(2, AgentAccess::ReadOnly, 4_001);
        assert_eq!(rx.try_recv().unwrap().unwrap_err(), ACCESS_CHANGED);
    }

    #[test]
    fn visibility_and_redaction() {
        let (mut c, mut h) = (AgentCore::new(1_000), Fake::new());
        let ws = call(&mut c, &mut h, AppRequest::Workspaces, 0)
            .try_recv()
            .unwrap()
            .unwrap();
        let ids: Vec<u64> = ws
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, vec![1, 2, 3], "Off is invisible");
        let panes = call(&mut c, &mut h, AppRequest::Panes { workspace: None }, 0)
            .try_recv()
            .unwrap()
            .unwrap();
        assert!(!panes.to_string().contains("14"));
        assert!(
            call(&mut c, &mut h, AppRequest::Panes { workspace: Some(4) }, 0)
                .try_recv()
                .unwrap()
                .is_err()
        );
        let out = call(
            &mut c,
            &mut h,
            AppRequest::Output {
                pane: 11,
                lines: None,
            },
            0,
        )
        .try_recv()
        .unwrap()
        .unwrap();
        assert!(
            !out["text"].as_str().unwrap().contains("HASHVALUE"),
            "redacted"
        );
        assert!(
            call(
                &mut c,
                &mut h,
                AppRequest::Output {
                    pane: 14,
                    lines: None
                },
                0
            )
            .try_recv()
            .unwrap()
            .is_err()
        );
        // Polling reads are one audit entry.
        for i in 0..10 {
            drop(call(
                &mut c,
                &mut h,
                AppRequest::Output {
                    pane: 11,
                    lines: Some(5),
                },
                100 + i * 200,
            ));
        }
        assert_eq!(
            c.audit
                .entries()
                .iter()
                .filter(|e| e.tool == Tool::ReadOutput && e.pane == Some(11))
                .count(),
            2,
            "the first read, then one for the burst"
        );
    }

    #[test]
    fn open_session_needs_approval_at_approve() {
        let (mut c, mut h) = (AgentCore::new(1_000), Fake::new());
        let open = |ws| AppRequest::Open {
            workspace: ws,
            session: "core-sw-01".into(),
        };
        assert!(
            call(&mut c, &mut h, open(1), 0)
                .try_recv()
                .unwrap()
                .is_err()
        );
        assert_eq!(
            call(&mut c, &mut h, open(3), 0)
                .try_recv()
                .unwrap()
                .unwrap()["pane_id"],
            99
        );
        let mut rx = call(&mut c, &mut h, open(2), 0);
        assert!(rx.try_recv().is_err());
        c.answer(&mut h, c.approvals.pending()[0].id, Choice::Allow, 1);
        assert!(rx.try_recv().unwrap().is_ok());
        assert_eq!(h.opened.len(), 2);
    }

    #[test]
    fn endpoint_file_written_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let mut a = AgentRuntime::new(dir.path(), 300);
        assert_eq!(a.token.len(), 64);
        assert_eq!(load_or_create_token(dir.path()), a.token, "token kept");
        a.sync(true, Some(0), rt.handle(), std::sync::Arc::new(|| {}));
        assert!(a.running(), "{:?}", a.error);
        let ep = facterm_mcp::shim::Endpoint::load(dir.path()).unwrap();
        assert_eq!(ep.url, a.url().unwrap());
        assert_eq!(ep.token, a.token);
        a.sync(false, None, rt.handle(), std::sync::Arc::new(|| {}));
        assert!(
            facterm_mcp::shim::Endpoint::load(dir.path()).is_err(),
            "removed when stopped"
        );
        let old = a.token.clone();
        a.regenerate();
        assert_ne!(a.token, old);
        a.sync(true, Some(0), rt.handle(), std::sync::Arc::new(|| {}));
        drop(a);
        assert!(
            facterm_mcp::shim::Endpoint::load(dir.path()).is_err(),
            "removed on exit"
        );
    }

    #[test]
    fn windows_uses_the_console_shim() {
        let (cmd, args) = mcp_launch(r"C:\Program Files\facterm\facterm.exe", true);
        assert_eq!(cmd, r"C:\Program Files\facterm\facterm-mcp.exe");
        assert!(args.is_empty());
        let (cmd, args) = mcp_launch("/usr/bin/facterm", false);
        assert_eq!(
            (cmd.as_str(), args),
            ("/usr/bin/facterm", vec!["mcp".to_string()])
        );
        let w = snippets_for(r"C:\Program Files\facterm\facterm.exe", "u", "t", true);
        assert_eq!(
            w[0].1,
            r#"claude mcp add facterm -- "C:\Program Files\facterm\facterm-mcp.exe""#
        );
        assert!(
            w[1].1.contains("facterm-mcp.exe") && !w[1].1.contains("\"mcp\""),
            "{}",
            w[1].1
        );
    }

    #[test]
    fn snippets_use_current_exe() {
        let s = snippets_for(
            "/Applications/facterm.app/Contents/MacOS/facterm",
            "http://127.0.0.1:39127/mcp",
            "tok",
            false,
        );
        assert_eq!(
            s[0].1,
            "claude mcp add facterm -- /Applications/facterm.app/Contents/MacOS/facterm mcp"
        );
        assert!(s[1].1.contains("\"args\": [\n") || s[1].1.contains("\"mcp\""));
        assert!(s[2].1.contains("Bearer tok"));
        let w = snippets_for(r"C:\Program Files\facterm\facterm.exe", "u", "t", false);
        assert!(
            w[0].1
                .contains("\"C:\\Program Files\\facterm\\facterm.exe\" mcp"),
            "{}",
            w[0].1
        );
    }
}
