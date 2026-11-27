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
    pub root: PaneNode,
    pub focused: PaneId,
    #[serde(default)]
    pub zoomed: Option<PaneId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub agent_access: AgentAccess,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub active_tab: usize,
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
                tabs: Vec::new(),
                active_tab: 0,
            }],
            active: 0,
            next_id: 2,
        }
    }
}

impl WorkspaceState {
    /// A fresh id, unique across workspaces, tabs and panes.
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

impl Versioned for WorkspaceState {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}
