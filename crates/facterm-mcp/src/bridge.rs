//! Requests from the MCP server (tokio) to the app (UI thread), which owns
//! the panes and answers once per frame.

use crate::gate::Tool;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppRequest {
    Workspaces,
    Panes {
        workspace: Option<u64>,
    },
    /// The last `lines` lines of scrollback + screen; `None` = the screen.
    /// Reply: `{"text": "..."}`.
    Output {
        pane: u64,
        lines: Option<usize>,
    },
    /// Agent input; the app applies the gate (and may wait for approval).
    Send {
        pane: u64,
        bytes: Vec<u8>,
        tool: Tool,
        text: String,
    },
    Open {
        workspace: u64,
        session: String,
    },
    Tftp,
}

pub type Reply = oneshot::Sender<Result<Value, String>>;

#[derive(Clone)]
pub struct Bridge {
    tx: mpsc::Sender<(AppRequest, Reply)>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

pub const APP_GONE: &str = "facterm is closing; try again when it is running.";

/// A bridge and the receiver the app polls. `wake` should repaint the UI.
pub fn channel(wake: Arc<dyn Fn() + Send + Sync>) -> (Bridge, mpsc::Receiver<(AppRequest, Reply)>) {
    let (tx, rx) = mpsc::channel(256);
    (Bridge { tx, wake }, rx)
}

impl Bridge {
    pub async fn call(&self, req: AppRequest) -> Result<Value, String> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send((req, tx))
            .await
            .map_err(|_| APP_GONE.to_string())?;
        (self.wake)();
        rx.await.map_err(|_| APP_GONE.to_string())?
    }

    /// The text of an `Output` reply.
    pub async fn output(&self, pane: u64, lines: Option<usize>) -> Result<String, String> {
        let v = self.call(AppRequest::Output { pane, lines }).await?;
        Ok(v["text"].as_str().unwrap_or_default().to_string())
    }
}
