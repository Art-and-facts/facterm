//! Background SSH connections without a terminal, one per saved session,
//! shared by the tunnel manager, monitoring, automation and backups.
//! Questions asked while authenticating (password, OTP) are queued and shown
//! by the app as a dialog.

use crate::connect::{ConnectDeps, ssh_config};
use facterm_core::profile::SessionProfile;
use facterm_transports::ssh::conn::SshConnection;
use facterm_transports::ssh::{HostKeys, PromptRequest};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Clone)]
pub enum Link {
    Connecting,
    Ready(Arc<SshConnection>),
    Failed(String),
}

impl Link {
    pub fn label(&self) -> String {
        match self {
            Link::Connecting => "connecting…".into(),
            Link::Ready(c) if c.is_closed() => "disconnected".into(),
            Link::Ready(_) => "connected".into(),
            Link::Failed(e) => format!("failed: {e}"),
        }
    }

    pub fn ready(&self) -> Option<Arc<SshConnection>> {
        match self {
            Link::Ready(c) if !c.is_closed() => Some(c.clone()),
            _ => None,
        }
    }
}

/// A question waiting for the user.
pub struct Question {
    pub session: String,
    pub req: PromptRequest,
}

pub struct Pool {
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
    links: HashMap<String, (String, Arc<Mutex<Link>>)>,
    questions: Arc<Mutex<Vec<Question>>>,
}

impl Pool {
    pub fn new(rt: tokio::runtime::Handle, ctx: egui::Context) -> Pool {
        Pool {
            rt,
            ctx,
            links: HashMap::new(),
            questions: Default::default(),
        }
    }

    pub fn link(&self, profile_id: &str) -> Option<Link> {
        self.links.get(profile_id).map(|(_, l)| l.lock().clone())
    }

    /// Profile ids with a link, and the session name.
    pub fn sessions(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = self
            .links
            .iter()
            .map(|(id, (name, _))| (id.clone(), name.clone()))
            .collect();
        v.sort_by(|a, b| facterm_core::library::natural_cmp(&a.1, &b.1));
        v
    }

    /// Connects unless a live or pending link exists. Returns its state.
    pub fn ensure(&mut self, p: &SessionProfile, deps: &ConnectDeps) -> Link {
        if let Some((_, l)) = self.links.get(&p.id) {
            let cur = l.lock().clone();
            match &cur {
                Link::Connecting => return cur,
                Link::Ready(c) if !c.is_closed() => return cur,
                _ => {}
            }
        }
        self.connect(p, deps)
    }

    /// (Re)connects, dropping any previous link of this session.
    pub fn connect(&mut self, p: &SessionProfile, deps: &ConnectDeps) -> Link {
        self.disconnect(&p.id);
        let state = Arc::new(Mutex::new(Link::Connecting));
        self.links
            .insert(p.id.clone(), (p.name.clone(), state.clone()));
        let cfg = match ssh_config(p, deps) {
            Ok(c) => c,
            Err(e) => {
                *state.lock() = Link::Failed(e.clone());
                return Link::Failed(e);
            }
        };
        let keys: Arc<dyn HostKeys> = deps.host_keys.clone();
        let (tx, mut rx) = mpsc::unbounded_channel::<PromptRequest>();
        let questions = self.questions.clone();
        let name = p.name.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            while let Some(req) = rx.recv().await {
                questions.lock().push(Question {
                    session: name.clone(),
                    req,
                });
                ctx.request_repaint();
            }
        });
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let r = SshConnection::connect(cfg, keys, Some(tx)).await;
            *state.lock() = match r {
                Ok(c) => Link::Ready(Arc::new(c)),
                Err(e) => Link::Failed(e),
            };
            ctx.request_repaint();
        });
        Link::Connecting
    }

    pub fn disconnect(&mut self, profile_id: &str) {
        if let Some((_, l)) = self.links.remove(profile_id)
            && let Link::Ready(c) = l.lock().clone()
        {
            self.rt.spawn(async move { c.close().await });
        }
    }

    /// The oldest unanswered question, if any.
    pub fn take_question(&self) -> Option<Question> {
        let mut q = self.questions.lock();
        (!q.is_empty()).then(|| q.remove(0))
    }

    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.rt.clone()
    }
}
