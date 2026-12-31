//! Pure access decisions, the approval queue and the audit log.

use facterm_core::workspace::AgentAccess;
use std::collections::{HashMap, VecDeque};

/// The MCP tools facterm offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    ListWorkspaces,
    ListPanes,
    ReadOutput,
    WaitFor,
    SendInput,
    RunCommand,
    OpenSession,
    TftpStatus,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::ListWorkspaces,
        Tool::ListPanes,
        Tool::ReadOutput,
        Tool::WaitFor,
        Tool::SendInput,
        Tool::RunCommand,
        Tool::OpenSession,
        Tool::TftpStatus,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::ListWorkspaces => "list_workspaces",
            Tool::ListPanes => "list_panes",
            Tool::ReadOutput => "read_output",
            Tool::WaitFor => "wait_for",
            Tool::SendInput => "send_input",
            Tool::RunCommand => "run_command",
            Tool::OpenSession => "open_session",
            Tool::TftpStatus => "tftp_status",
        }
    }

    /// Sends bytes to a device or opens a session.
    pub fn writes(self) -> bool {
        matches!(self, Tool::SendInput | Tool::RunCommand | Tool::OpenSession)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(String),
    /// Needs the user's Allow in the pane.
    Ask,
}

/// What `tool` may do in a workspace at `level`.
pub fn decide(level: AgentAccess, tool: Tool) -> Decision {
    match (level, tool.writes()) {
        (AgentAccess::Off, _) => Decision::Deny("This workspace is not shared with agents.".into()),
        (AgentAccess::Full, _) | (_, false) => Decision::Allow,
        (AgentAccess::ReadOnly, true) => {
            Decision::Deny("This workspace is shared read-only: agents cannot send input.".into())
        }
        (AgentAccess::Approve, true) => Decision::Ask,
    }
}

/// "Allow all for 10 minutes".
pub const ALLOW_ALL_MS: i64 = 10 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRequest {
    pub id: u64,
    pub workspace: u64,
    pub pane: u64,
    pub tool: Tool,
    pub text: String,
    pub created_ms: i64,
}

/// Requests waiting for the user, and per-workspace "allow all" windows.
pub struct Approvals {
    timeout_ms: i64,
    next: u64,
    pending: Vec<PendingRequest>,
    allow_until: HashMap<u64, i64>,
}

impl Approvals {
    pub fn new(timeout_ms: i64) -> Approvals {
        Approvals {
            timeout_ms,
            next: 1,
            pending: Vec::new(),
            allow_until: HashMap::new(),
        }
    }

    pub fn set_timeout(&mut self, timeout_ms: i64) {
        self.timeout_ms = timeout_ms;
    }

    pub fn request(&mut self, workspace: u64, pane: u64, tool: Tool, text: &str, now: i64) -> u64 {
        let id = self.next;
        self.next += 1;
        self.pending.push(PendingRequest {
            id,
            workspace,
            pane,
            tool,
            text: text.into(),
            created_ms: now,
        });
        id
    }

    fn take(&mut self, id: u64) -> Option<PendingRequest> {
        let i = self.pending.iter().position(|p| p.id == id)?;
        Some(self.pending.remove(i))
    }

    pub fn allow(&mut self, id: u64, _now: i64) -> Option<PendingRequest> {
        self.take(id)
    }

    /// Allow this request and every request of its workspace for 10 minutes.
    pub fn allow_all(&mut self, id: u64, now: i64) -> Option<PendingRequest> {
        let p = self.take(id)?;
        self.allow_until.insert(p.workspace, now + ALLOW_ALL_MS);
        Some(p)
    }

    pub fn deny(&mut self, id: u64) -> Option<PendingRequest> {
        self.take(id)
    }

    /// Requests older than the timeout, removed (they count as denied).
    pub fn expire(&mut self, now: i64) -> Vec<u64> {
        let limit = self.timeout_ms;
        let (old, keep): (Vec<_>, Vec<_>) = self
            .pending
            .drain(..)
            .partition(|p| now - p.created_ms > limit);
        self.pending = keep;
        old.into_iter().map(|p| p.id).collect()
    }

    pub fn pending(&self) -> &[PendingRequest] {
        &self.pending
    }

    pub fn pending_for_pane(&self, pane: u64) -> impl Iterator<Item = &PendingRequest> {
        self.pending.iter().filter(move |p| p.pane == pane)
    }

    pub fn auto_allowed(&self, workspace: u64, now: i64) -> bool {
        self.allow_until
            .get(&workspace)
            .is_some_and(|until| now < *until)
    }

    /// The workspace's level changed: end its allow-all window.
    pub fn revoke_workspace(&mut self, workspace: u64) {
        self.allow_until.remove(&workspace);
    }

    /// Kill switch: drop every pending request and window; returns the ids.
    pub fn clear(&mut self) -> Vec<u64> {
        self.allow_until.clear();
        self.pending.drain(..).map(|p| p.id).collect()
    }
}

pub const AUDIT_MAX: usize = 2_000;
pub const AUDIT_TEXT_MAX: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub time_ms: i64,
    pub tool: Tool,
    pub workspace: Option<u64>,
    pub pane: Option<u64>,
    pub text: String,
    pub decision: String,
}

impl AuditEntry {
    pub fn new(
        time_ms: i64,
        tool: Tool,
        workspace: Option<u64>,
        pane: Option<u64>,
        text: &str,
        decision: &str,
    ) -> AuditEntry {
        let text = if text.chars().count() > AUDIT_TEXT_MAX {
            format!("{}…", text.chars().take(AUDIT_TEXT_MAX).collect::<String>())
        } else {
            text.to_string()
        };
        AuditEntry {
            time_ms,
            tool,
            workspace,
            pane,
            text,
            decision: decision.into(),
        }
    }
}

#[derive(Default)]
pub struct AuditLog(VecDeque<AuditEntry>);

impl AuditLog {
    pub fn push(&mut self, e: AuditEntry) {
        if self.0.len() == AUDIT_MAX {
            self.0.pop_front();
        }
        self.0.push_back(e);
    }

    pub fn entries(&self) -> &VecDeque<AuditEntry> {
        &self.0
    }
}

/// Control characters, and the invisible format characters (bidi overrides,
/// zero-width, line separators) that could disguise what is being approved.
pub fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32, 0xAD | 0x61C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF)
}

/// Text for the approval banner: control characters made visible.
pub fn escape_for_banner(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if is_hidden(c) => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentAccess::*;

    const READS: [Tool; 5] = [
        Tool::ListWorkspaces,
        Tool::ListPanes,
        Tool::ReadOutput,
        Tool::WaitFor,
        Tool::TftpStatus,
    ];
    const WRITES: [Tool; 3] = [Tool::SendInput, Tool::RunCommand, Tool::OpenSession];

    #[test]
    fn every_level_every_tool() {
        assert_eq!(Tool::ALL.len(), READS.len() + WRITES.len());
        for t in Tool::ALL {
            assert!(matches!(decide(Off, t), Decision::Deny(_)), "{t:?} at Off");
            assert_eq!(decide(Full, t), Decision::Allow, "{t:?} at Full");
        }
        for t in READS {
            assert_eq!(decide(ReadOnly, t), Decision::Allow, "{t:?}");
            assert_eq!(decide(Approve, t), Decision::Allow, "{t:?}");
        }
        for t in WRITES {
            assert!(
                matches!(decide(ReadOnly, t), Decision::Deny(m) if m.contains("read-only")),
                "{t:?}"
            );
            assert_eq!(decide(Approve, t), Decision::Ask, "{t:?}");
        }
    }

    #[test]
    fn approval_allow_deny_expire() {
        let mut a = Approvals::new(300_000);
        let r1 = a.request(1, 10, Tool::SendInput, "ls\r", 0);
        let r2 = a.request(1, 11, Tool::RunCommand, "show ver", 0);
        let r3 = a.request(2, 12, Tool::SendInput, "x", 100_000);
        assert_eq!(a.pending().len(), 3);
        assert_eq!(a.allow(r1, 1).map(|p| p.text), Some("ls\r".into()));
        assert!(a.allow(r1, 2).is_none(), "answered once");
        assert_eq!(a.deny(r2).map(|p| p.pane), Some(11));
        assert_eq!(a.expire(300_000), Vec::<u64>::new(), "not yet");
        assert_eq!(a.expire(400_001), vec![r3]);
        assert!(a.pending().is_empty());
        assert_eq!(a.pending_for_pane(12).count(), 0);
    }

    #[test]
    fn allow_all_window_per_workspace() {
        let mut a = Approvals::new(300_000);
        let r = a.request(1, 10, Tool::SendInput, "ls", 0);
        assert!(!a.auto_allowed(1, 0));
        a.allow_all(r, 1_000);
        assert!(a.auto_allowed(1, 1_000 + ALLOW_ALL_MS - 1));
        assert!(!a.auto_allowed(1, 1_000 + ALLOW_ALL_MS), "window ends");
        assert!(!a.auto_allowed(2, 2_000), "per workspace");
        a.revoke_workspace(1);
        assert!(
            !a.auto_allowed(1, 2_000),
            "lowering the level ends the window"
        );
    }

    #[test]
    fn kill_switch_clears_pending() {
        let mut a = Approvals::new(300_000);
        let r1 = a.request(1, 10, Tool::SendInput, "a", 0);
        let r2 = a.request(1, 10, Tool::SendInput, "b", 0);
        let r3 = a.request(3, 30, Tool::SendInput, "c", 0);
        a.allow_all(r3, 0);
        let mut cleared = a.clear();
        cleared.sort();
        assert_eq!(cleared, vec![r1, r2]);
        assert!(a.pending().is_empty());
        assert!(!a.auto_allowed(3, 1), "windows end too");
    }

    #[test]
    fn audit_caps() {
        let mut log = AuditLog::default();
        for i in 0..(AUDIT_MAX + 10) {
            log.push(AuditEntry::new(
                i as i64,
                Tool::SendInput,
                Some(1),
                Some(2),
                &"x".repeat(900),
                "allowed",
            ));
        }
        assert_eq!(log.entries().len(), AUDIT_MAX);
        assert_eq!(log.entries().front().unwrap().time_ms, 10, "oldest dropped");
        assert_eq!(
            log.entries().back().unwrap().text.chars().count(),
            AUDIT_TEXT_MAX + 1,
            "truncated with …"
        );
    }

    #[test]
    fn banner_escapes_controls() {
        assert_eq!(escape_for_banner("ls -l\r"), "ls -l\\r");
        assert_eq!(
            escape_for_banner("a\nb\t\x1b[2J\x07"),
            "a\\nb\\t\\x1b[2J\\x07"
        );
        assert_eq!(escape_for_banner("héllo \\ ok"), "héllo \\\\ ok");
        // Bidi overrides and zero-width characters cannot disguise the text.
        assert_eq!(
            escape_for_banner("rm\u{202e}txt.sh\u{200b}\u{2028}"),
            "rm\\u{202e}txt.sh\\u{200b}\\u{2028}"
        );
    }
}
