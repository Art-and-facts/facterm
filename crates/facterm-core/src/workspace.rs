//! Workspaces: named sets of tabs, each with an agent access level.

use crate::layout::{PaneId, PaneNode};
use crate::store::Versioned;
use serde::{Deserialize, Serialize};

/// How much an AI agent connected over MCP may do in a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccess {
    #[default]
    Off,
    ReadOnly,
    Approve,
    Full,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: u64,
    /// User-set title; `None` follows the focused pane.
    #[serde(default)]
    pub title: Option<String>,
    /// User-set colour; `None` follows the focused pane's session.
    #[serde(default)]
    pub color: Option<crate::profile::TagColor>,
    pub root: PaneNode,
    pub focused: PaneId,
    #[serde(default)]
    pub zoomed: Option<PaneId>,
    /// File explorer column shown for this tab.
    #[serde(default)]
    pub explorer: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub agent_access: AgentAccess,
    /// Agents read output unredacted (off: same redaction as the AI panel).
    #[serde(default)]
    pub agent_raw: bool,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub active_tab: usize,
    /// MultiExec state (keyboard and paste fan-out) for this workspace.
    #[serde(default)]
    pub multiexec: crate::input::MultiExec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceState {
    pub version: u32,
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub active: usize,
    pub next_id: u64,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            workspaces: vec![Workspace {
                id: 1,
                name: "Default".to_string(),
                agent_access: AgentAccess::Off,
                agent_raw: false,
                tabs: Vec::new(),
                active_tab: 0,
                multiexec: Default::default(),
            }],
            active: 0,
            next_id: 2,
        }
    }
}

impl WorkspaceState {
    fn empty_workspace(&mut self, name: &str) -> Workspace {
        Workspace {
            id: self.alloc_id(),
            name: name.to_string(),
            agent_access: AgentAccess::Off,
            agent_raw: false,
            tabs: Vec::new(),
            active_tab: 0,
            multiexec: Default::default(),
        }
    }

    /// Append a new, empty workspace (agent access Off); returns its index.
    pub fn add(&mut self, name: &str) -> usize {
        let name = name.trim();
        let ws = self.empty_workspace(if name.is_empty() { "Workspace" } else { name });
        self.workspaces.push(ws);
        self.workspaces.len() - 1
    }

    pub fn rename(&mut self, i: usize, name: &str) {
        let name = name.trim();
        if let Some(w) = self.workspaces.get_mut(i)
            && !name.is_empty()
        {
            w.name = name.to_string();
        }
    }

    pub fn switch(&mut self, i: usize) {
        if i < self.workspaces.len() {
            self.active = i;
        }
    }

    /// Remove workspace `i`. One workspace always remains (a fresh "Default").
    pub fn remove(&mut self, i: usize) -> Option<Workspace> {
        if i >= self.workspaces.len() {
            return None;
        }
        let gone = self.workspaces.remove(i);
        if self.workspaces.is_empty() {
            let d = self.empty_workspace("Default");
            self.workspaces.push(d);
        }
        if self.active > i || self.active >= self.workspaces.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(gone)
    }

    /// A fresh id, unique across workspaces, tabs and panes.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

impl WorkspaceState {
    /// Make a loaded state self-consistent: at least one workspace, indices in
    /// range, focus/zoom pointing at panes that exist, unique pane ids, and a
    /// `next_id` above every id in use.
    pub fn repair(&mut self) {
        if self.workspaces.is_empty() {
            let next = self.next_id;
            *self = WorkspaceState::default();
            self.next_id = self.next_id.max(next);
        }
        let mut max = 0u64;
        for ws in &self.workspaces {
            max = max.max(ws.id);
            for t in &ws.tabs {
                max = max.max(t.id);
                for p in t.root.leaves() {
                    max = max.max(p.0);
                }
            }
        }
        let mut next = max.max(self.next_id.saturating_sub(1)) + 1;
        let mut seen = std::collections::HashSet::new();
        for ws in &mut self.workspaces {
            for t in &mut ws.tabs {
                t.root.for_each_pane_mut(&mut |p| {
                    if !seen.insert(*p) {
                        *p = PaneId(next);
                        seen.insert(*p);
                        next += 1;
                    }
                });
                if !t.root.contains(t.focused) {
                    t.focused = t.root.leaves()[0];
                }
                if t.zoomed.is_some_and(|z| !t.root.contains(z)) {
                    t.zoomed = None;
                }
            }
            if ws.active_tab >= ws.tabs.len() {
                ws.active_tab = 0;
            }
        }
        if self.active >= self.workspaces.len() {
            self.active = 0;
        }
        self.next_id = next;
    }
}

impl Versioned for WorkspaceState {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}
