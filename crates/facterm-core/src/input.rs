//! Every write to a pane goes through here, tagged with where it came from.
//! MultiExec fan-out happens only in [`route`].

use crate::layout::PaneId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Keyboard,
    Paste,
    /// Already fanned out (re-routing it is harmless).
    MultiExec,
    /// Text inserted from the AI panel: the user's action, but never broadcast.
    AiInsert,
    /// An MCP agent: governed by workspace access, never broadcast.
    Agent,
}

/// MultiExec state of one workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MultiExec {
    /// Not saved: MultiExec always starts off, so typing never fans out to
    /// devices without the user turning it on in this run.
    #[serde(skip)]
    pub on: bool,
    pub excluded: BTreeSet<PaneId>,
}

impl MultiExec {
    pub fn includes(&self, p: PaneId) -> bool {
        self.on && !self.excluded.contains(&p)
    }
}

/// The panes that receive a write from `from`. Never a pane outside
/// `ws_panes` and never a dead one; `from` comes first when it is a target.
pub fn route(
    src: Source,
    from: PaneId,
    ws_panes: &[PaneId],
    live: &dyn Fn(PaneId) -> bool,
    mx: &MultiExec,
) -> Vec<PaneId> {
    if !ws_panes.contains(&from) || !live(from) {
        return Vec::new();
    }
    let broadcast =
        matches!(src, Source::Keyboard | Source::Paste | Source::MultiExec) && mx.includes(from);
    if !broadcast {
        return vec![from];
    }
    let mut out = vec![from];
    out.extend(
        ws_panes
            .iter()
            .copied()
            .filter(|p| *p != from && live(*p) && !mx.excluded.contains(p)),
    );
    out
}
