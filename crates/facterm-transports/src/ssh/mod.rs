//! SSH sessions (russh): host-key trust on first use, password / key / agent /
//! keyboard-interactive auth with prompts typed in the terminal, then a shell.

pub mod algos;
pub mod auth;
pub mod conn;
pub mod forward;
pub mod socks;

pub use auth::AgentSource;

use crate::sftp::SftpBackend;
use auth::{
    PromptLine, PromptStep, connect_agent, expand_tilde, is_password_prompt, key_is_encrypted,
};
use facterm_core::files::Files;
use facterm_core::known_hosts::{HostCheck, changed_message, fingerprint};
use facterm_core::profile::SshAuth;
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use parking_lot::Mutex;
use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{Algorithm, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{AlgorithmKind, ChannelMsg, Disconnect, MethodKind};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// One SSH endpoint (the target or a jump host) with its credentials.
#[derive(Clone, Default)]
pub struct SshTarget {
    /// Session name, used in jump-host messages.
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuth,
    pub key_path: Option<String>,
    pub password: Option<String>,
    pub passphrase: Option<String>,
    pub legacy: bool,
}

impl std::fmt::Debug for SshTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshTarget")
            .field("name", &self.name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("auth", &self.auth)
            .field("key_path", &self.key_path)
            .field("legacy", &self.legacy)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct SshConfig {
    pub target: SshTarget,
    /// Hosts to hop through, in order.
    pub jumps: Vec<SshTarget>,
    /// Zero disables keepalives.
    pub keepalive: Duration,
    /// Limit for TCP connect plus key exchange, per hop.
    pub connect_timeout: Duration,
    /// Home folder for `~` in key paths (`None`: the user's home).
    pub home: Option<PathBuf>,
    /// Agent to use (`None`: the platform default).
    pub agent_override: Option<AgentSource>,
    /// Longest wait for any single server reply once connected (auth steps,
    /// opening the shell). Time spent typing at a prompt does not count.
    pub auth_timeout: Duration,
    /// Reach the first hop through this proxy.
    pub proxy: Option<crate::proxy::ProxyTarget>,
    /// Forwards started once the session is up (those marked auto-start).
    pub forwards: Vec<facterm_core::profile::PortForward>,
    pub agent_forwarding: bool,
    pub compression: bool,
    /// Unanswered keepalives before the connection is dropped.
    pub keepalive_max: usize,
    /// Unknown host keys: ask, trust on first use, or refuse.
    pub host_key_policy: facterm_core::known_hosts::HostKeyPolicy,
}

impl SshConfig {
    pub fn new(target: SshTarget) -> SshConfig {
        SshConfig {
            target,
            jumps: Vec::new(),
            keepalive: Duration::from_secs(15),
            connect_timeout: Duration::from_secs(20),
            home: None,
            agent_override: None,
            auth_timeout: Duration::from_secs(30),
            proxy: None,
            forwards: Vec::new(),
            agent_forwarding: false,
            compression: false,
            keepalive_max: 3,
            host_key_policy: facterm_core::known_hosts::HostKeyPolicy::AcceptNew,
        }
    }
}

/// Known-hosts access for the transport (the app persists it).
pub trait HostKeys: Send + Sync {
    fn check(&self, host: &str, port: u16, fingerprint: &str) -> HostCheck;
    fn trust(&self, host: &str, port: u16, algorithm: &str, fingerprint: &str);
}

pub struct SshTransport {
    cfg: SshConfig,
    host_keys: Arc<dyn HostKeys>,
    routes: forward::RemoteRoutes,
}

impl SshTransport {
    pub fn new(cfg: SshConfig, host_keys: Arc<dyn HostKeys>) -> SshTransport {
        SshTransport {
            cfg,
            host_keys,
            routes: Default::default(),
        }
    }
}

/// A question asked during a headless connection (no terminal): the UI
/// shows it and answers through `reply` (`None` cancels).
pub struct PromptRequest {
    pub text: String,
    pub echo: bool,
    pub reply: tokio::sync::oneshot::Sender<Option<String>>,
}

impl std::fmt::Debug for PromptRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PromptRequest")
            .field("text", &self.text)
            .field("echo", &self.echo)
            .finish_non_exhaustive()
    }
}

pub type Prompter = mpsc::UnboundedSender<PromptRequest>;

/// Why a session ended early.
enum Fail {
    /// The user closed the pane: no error to show.
    Closed,
    Msg(String),
}

fn hostport(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn crlf(s: &str) -> Vec<u8> {
    s.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes()
}

/// Terminal I/O while the session is being set up.
struct Io {
    ctl: mpsc::UnboundedReceiver<Control>,
    ev: mpsc::Sender<Event>,
    size: TermSize,
    /// Keys typed while no prompt was waiting; fed to the next prompt,
    /// or to the shell once it opens.
    typed_ahead: std::collections::VecDeque<Vec<u8>>,
    /// Limit for one server reply in `race`, and who is waited on.
    step_limit: Duration,
    step_label: String,
    /// Headless: questions go here instead of the terminal. With no
    /// prompter and no terminal, questions fail.
    prompter: Option<Prompter>,
    headless: bool,
}

impl Io {
    async fn out(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.ev.send(Event::Output(bytes.into())).await;
    }

    async fn line(&self, s: &str) {
        let mut b = crlf(s);
        b.extend_from_slice(b"\r\n");
        self.out(b).await;
    }

    /// Ask a question in the terminal and read the answer.
    async fn prompt(&mut self, text: &str, echo: bool) -> Result<String, Fail> {
        if self.headless {
            let Some(p) = &self.prompter else {
                return Err(Fail::Msg(format!(
                    "“{}” needs an answer typed by hand. Save the password in the session, or use a key or the SSH agent.",
                    text.trim().trim_end_matches(':')
                )));
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            if p.send(PromptRequest {
                text: text.to_string(),
                echo,
                reply: tx,
            })
            .is_err()
            {
                return Err(Fail::Closed);
            }
            return match rx.await {
                Ok(Some(a)) => Ok(a),
                _ => Err(Fail::Msg("Authentication cancelled.".into())),
            };
        }
        // Like OpenSSH's readpassphrase: keys typed before the question was
        // shown (an impatient Enter) must not become the answer.
        self.typed_ahead.clear();
        self.out(crlf(text)).await;
        let mut line = PromptLine::new(echo);
        loop {
            let msg = match self.typed_ahead.pop_front() {
                Some(b) => Some(Control::Input(b)),
                None => self.ctl.recv().await,
            };
            match msg {
                Some(Control::Input(b)) => match line.feed(&b) {
                    PromptStep::Pending { echo } => {
                        if !echo.is_empty() {
                            self.out(echo).await;
                        }
                    }
                    PromptStep::Done(s) => {
                        let mut shown = line.take_echo();
                        shown.extend_from_slice(b"\r\n");
                        self.out(shown).await;
                        let rest = line.take_rest();
                        if !rest.is_empty() {
                            self.typed_ahead.push_front(rest);
                        }
                        return Ok(s);
                    }
                    PromptStep::Cancel => {
                        self.out(b"^C\r\n".to_vec()).await;
                        return Err(Fail::Msg("Authentication cancelled.".into()));
                    }
                },
                Some(Control::Resize(s)) => self.size = s,
                Some(Control::Break) => {}
                Some(Control::Close) | None => return Err(Fail::Closed),
            }
        }
    }

    /// Run `fut` while still honouring Close, Ctrl+C and resizes.
    async fn race<F: Future>(&mut self, fut: F) -> Result<F::Output, Fail> {
        let fut = tokio::time::timeout(self.step_limit, fut);
        tokio::pin!(fut);
        loop {
            tokio::select! {
                out = &mut fut => {
                    return out.map_err(|_| {
                        Fail::Msg(format!("{} stopped answering.", self.step_label))
                    });
                }
                msg = self.ctl.recv() => match msg {
                    Some(Control::Resize(s)) => self.size = s,
                    Some(Control::Input(b)) => {
                        if b.contains(&0x03) {
                            return Err(Fail::Msg("Connection cancelled.".into()));
                        }
                        self.typed_ahead.push_back(b);
                    }
                    Some(Control::Break) => {}
                    Some(Control::Close) | None => return Err(Fail::Closed),
                }
            }
        }
    }
}

#[derive(Default)]
struct HostState {
    /// Unknown key accepted for now; stored once auth succeeds.
    pending: Option<(String, String)>,
    refused: Option<String>,
}

pub(crate) struct Client {
    host: String,
    port: u16,
    keys: Arc<dyn HostKeys>,
    state: Arc<Mutex<HostState>>,
    ev: mpsc::Sender<Event>,
    routes: forward::RemoteRoutes,
    agent_forwarding: bool,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn auth_banner(
        &mut self,
        banner: &str,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let _ = self.ev.send(Event::Output(crlf(banner))).await;
        Ok(())
    }

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            self.state.lock().refused = Some(
                "The server sent a host certificate, which facterm does not accept yet.".into(),
            );
            return Ok(false);
        };
        let Ok(blob) = key.to_bytes() else {
            self.state.lock().refused = Some("The server's host key could not be read.".into());
            return Ok(false);
        };
        let fp = fingerprint(&blob);
        match self.keys.check(&self.host, self.port, &fp) {
            HostCheck::Trusted => Ok(true),
            HostCheck::Unknown => {
                self.state.lock().pending = Some((key.algorithm().to_string(), fp));
                Ok(true)
            }
            HostCheck::Changed { expected } => {
                self.state.lock().refused =
                    Some(changed_message(&self.host, self.port, &expected, &fp));
                Ok(false)
            }
        }
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        // Only forwards facterm asked for are accepted.
        let route = self
            .routes
            .lock()
            .get(&(connected_address.to_string(), connected_port))
            .cloned();
        match route {
            Some(r) => {
                reply.accept().await;
                tokio::spawn(forward::serve_forwarded(r, channel));
            }
            None => drop(reply),
        }
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if self.agent_forwarding {
            reply.accept().await;
            tokio::spawn(forward::serve_agent(channel));
        } else {
            drop(reply);
        }
        Ok(())
    }
}

enum HopErr {
    Proxy(String),
    Ssh(russh::Error),
}

/// A connected, authenticated hop.
struct Hop {
    handle: Handle<Client>,
}

fn describe(e: &russh::Error, t: &SshTarget) -> String {
    match e {
        russh::Error::NoCommonAlgo { kind, theirs, .. } => {
            if matches!(kind, AlgorithmKind::Key)
                && !theirs.is_empty()
                && theirs.iter().all(|a| a == "ssh-dss")
            {
                return "This device only offers DSA host keys, which facterm does not support. Use Telnet or a serial console.".into();
            }
            let hint = if t.legacy {
                ""
            } else {
                " If this is an older device, turn on “Allow legacy algorithms” in the session settings."
            };
            format!(
                "{} and facterm have no {} algorithm in common (it offers: {}).{hint}",
                hostport(&t.host, t.port),
                format!("{kind:?}").to_lowercase(),
                theirs.join(", ")
            )
        }
        russh::Error::IO(io) => format!("Could not connect to {}: {io}", hostport(&t.host, t.port)),
        russh::Error::Disconnect | russh::Error::HUP => {
            format!("{} closed the connection.", hostport(&t.host, t.port))
        }
        other => format!("{}: {other}", hostport(&t.host, t.port)),
    }
}

impl SshTransport {
    fn home(&self) -> PathBuf {
        self.cfg
            .home
            .clone()
            .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// TCP (or a channel through `via`), key exchange and host-key check.
    async fn connect_hop(
        &self,
        io: &mut Io,
        t: &SshTarget,
        via: Option<&Hop>,
        prefix: &str,
    ) -> Result<(Hop, Arc<Mutex<HostState>>), Fail> {
        let mut preferred = algos::preferred(t.legacy);
        if self.cfg.compression {
            preferred.compression = std::borrow::Cow::Borrowed(&[
                russh::compression::ZLIB_LEGACY,
                russh::compression::ZLIB,
                russh::compression::NONE,
            ]);
        }
        let config = Arc::new(client::Config {
            preferred,
            keepalive_interval: (!self.cfg.keepalive.is_zero()).then_some(self.cfg.keepalive),
            keepalive_max: self.cfg.keepalive_max.max(1),
            inactivity_timeout: None,
            nodelay: true,
            ..Default::default()
        });
        let state = Arc::new(Mutex::new(HostState::default()));
        let handler = Client {
            host: t.host.clone(),
            port: t.port,
            keys: self.host_keys.clone(),
            state: state.clone(),
            ev: io.ev.clone(),
            routes: self.routes.clone(),
            // Only the target is asked to forward the agent, so only it can open such channels.
            agent_forwarding: self.cfg.agent_forwarding,
        };
        let fut = async {
            match via {
                None if self.cfg.proxy.is_some() => {
                    let stream = crate::proxy::connect(
                        &t.host,
                        t.port,
                        self.cfg.proxy.as_ref(),
                        &t.username,
                        self.cfg.connect_timeout,
                    )
                    .await
                    .map_err(HopErr::Proxy)?;
                    client::connect_stream(config, stream, handler)
                        .await
                        .map_err(HopErr::Ssh)
                }
                None => client::connect(config, (t.host.as_str(), t.port), handler)
                    .await
                    .map_err(HopErr::Ssh),
                Some(hop) => {
                    let ch = hop
                        .handle
                        .channel_open_direct_tcpip(
                            t.host.clone(),
                            u32::from(t.port),
                            "127.0.0.1",
                            0,
                        )
                        .await
                        .map_err(HopErr::Ssh)?;
                    client::connect_stream(config, ch.into_stream(), handler)
                        .await
                        .map_err(HopErr::Ssh)
                }
            }
        };
        let limit = self.cfg.connect_timeout;
        match io.race(tokio::time::timeout(limit, fut)).await? {
            Err(_) => Err(Fail::Msg(format!(
                "{prefix}Connection to {} timed out after {} s.",
                hostport(&t.host, t.port),
                limit.as_secs()
            ))),
            Ok(Err(HopErr::Proxy(m))) => Err(Fail::Msg(format!("{prefix}{m}"))),
            Ok(Err(HopErr::Ssh(e))) => {
                let refused = state.lock().refused.take();
                Err(Fail::Msg(format!(
                    "{prefix}{}",
                    refused.unwrap_or_else(|| describe(&e, t))
                )))
            }
            Ok(Ok(handle)) => Ok((Hop { handle }, state)),
        }
    }

    async fn authenticate(
        &self,
        io: &mut Io,
        t: &SshTarget,
        h: &mut Handle<Client>,
        prefix: &str,
    ) -> Result<(), Fail> {
        let r = self.authenticate_inner(io, t, h, prefix).await;
        // russh reports a dropped connection as a plain auth failure.
        if r.is_err() && h.is_closed() {
            if let Err(Fail::Closed) = r {
                return r;
            }
            return Err(Fail::Msg(format!(
                "{prefix}{} closed the connection during authentication.",
                hostport(&t.host, t.port)
            )));
        }
        r
    }

    async fn authenticate_inner(
        &self,
        io: &mut Io,
        t: &SshTarget,
        h: &mut Handle<Client>,
        prefix: &str,
    ) -> Result<(), Fail> {
        let who = format!("{}@{}", t.username, t.host);
        let gone = |h: &Handle<Client>| -> Result<(), Fail> {
            if h.is_closed() {
                Err(Fail::Msg(String::new()))
            } else {
                Ok(())
            }
        };
        let failed = |e: russh::Error| Fail::Msg(format!("{prefix}{}", describe(&e, t)));
        let methods = match io
            .race(h.authenticate_none(&t.username))
            .await?
            .map_err(failed)?
        {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure {
                remaining_methods, ..
            } => remaining_methods,
        };
        let allows = |m: MethodKind| methods.is_empty() || methods.contains(&m);

        let by_key = match t.auth {
            SshAuth::Key if allows(MethodKind::PublicKey) => self.try_key(io, t, h, prefix).await?,
            SshAuth::Agent if allows(MethodKind::PublicKey) => {
                self.try_agent(io, t, h, prefix).await?
            }
            _ => false,
        };
        if by_key {
            return Ok(());
        }

        gone(h)?;
        let stored = t.password.clone().filter(|p| !p.is_empty());
        if allows(MethodKind::KeyboardInteractive)
            && self.try_kbd(io, t, h, stored.as_deref(), prefix).await?
        {
            return Ok(());
        }
        gone(h)?;
        if allows(MethodKind::Password) {
            if let Some(pw) = &stored {
                let r = io
                    .race(h.authenticate_password(&t.username, pw))
                    .await?
                    .map_err(failed)?;
                if r.success() {
                    return Ok(());
                }
            }
            gone(h)?;
            for _ in 0..3 {
                let pw = io
                    .prompt(&format!("{prefix}{who}'s password: "), false)
                    .await?;
                let r = io
                    .race(h.authenticate_password(&t.username, pw))
                    .await?
                    .map_err(failed)?;
                if r.success() {
                    return Ok(());
                }
                gone(h)?;
                io.line("Permission denied, please try again.").await;
            }
        } else if allows(MethodKind::KeyboardInteractive) {
            // Keyboard-interactive only: two more rounds typed by hand.
            for _ in 0..2 {
                if self.try_kbd(io, t, h, None, prefix).await? {
                    return Ok(());
                }
            }
        }
        Err(Fail::Msg(format!(
            "{prefix}Authentication failed for {who}."
        )))
    }

    async fn try_kbd(
        &self,
        io: &mut Io,
        t: &SshTarget,
        h: &mut Handle<Client>,
        stored: Option<&str>,
        prefix: &str,
    ) -> Result<bool, Fail> {
        let failed = |e: russh::Error| Fail::Msg(format!("{prefix}{}", describe(&e, t)));
        let mut resp = io
            .race(h.authenticate_keyboard_interactive_start(&t.username, None))
            .await?
            .map_err(failed)?;
        let mut stored = stored;
        loop {
            match resp {
                KeyboardInteractiveAuthResponse::Success => return Ok(true),
                KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
                KeyboardInteractiveAuthResponse::InfoRequest {
                    instructions,
                    prompts,
                    ..
                } => {
                    if !instructions.is_empty() {
                        io.line(&instructions).await;
                    }
                    let mut answers = Vec::with_capacity(prompts.len());
                    for p in prompts {
                        match stored {
                            Some(pw) if is_password_prompt(&p.prompt) => {
                                answers.push(pw.to_string());
                                stored = None;
                            }
                            _ => answers
                                .push(io.prompt(&format!("{prefix}{}", p.prompt), p.echo).await?),
                        }
                    }
                    resp = io
                        .race(h.authenticate_keyboard_interactive_respond(answers))
                        .await?
                        .map_err(failed)?;
                }
            }
        }
    }

    async fn try_key(
        &self,
        io: &mut Io,
        t: &SshTarget,
        h: &mut Handle<Client>,
        prefix: &str,
    ) -> Result<bool, Fail> {
        let Some(raw) = t.key_path.as_deref().filter(|p| !p.trim().is_empty()) else {
            io.line(&format!("{prefix}No key file is set for this session."))
                .await;
            return Ok(false);
        };
        let path = expand_tilde(raw.trim(), &self.home());
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                io.line(&format!("{prefix}Could not read the key {raw}: {e}"))
                    .await;
                return Ok(false);
            }
        };
        let encrypted = key_is_encrypted(&text);
        let mut pass = t.passphrase.clone().filter(|p| !p.is_empty());
        let mut tries = 0;
        let key = loop {
            if encrypted && pass.is_none() {
                tries += 1;
                pass = Some(
                    io.prompt(&format!("{prefix}Passphrase for {raw}: "), false)
                        .await?,
                );
            }
            match russh::keys::decode_secret_key(&text, pass.as_deref()) {
                Ok(k) => break k,
                Err(_) if encrypted && tries < 3 => {
                    if tries > 0 {
                        io.line("Wrong passphrase, try again.").await;
                    }
                    pass = None;
                }
                Err(e) => {
                    io.line(&format!("{prefix}Could not use the key {raw}: {e}"))
                        .await;
                    return Ok(false);
                }
            }
        };
        let hash = match key.algorithm() {
            Algorithm::Rsa { .. } => h.best_supported_rsa_hash().await.ok().flatten().flatten(),
            _ => None,
        };
        let r = io
            .race(h.authenticate_publickey(
                &t.username,
                PrivateKeyWithHashAlg::new(Arc::new(key), hash),
            ))
            .await?
            .map_err(|e| Fail::Msg(format!("{prefix}{}", describe(&e, t))))?;
        if !r.success() {
            io.line(&format!("{prefix}The server did not accept the key {raw}."))
                .await;
        }
        Ok(r.success())
    }

    async fn try_agent(
        &self,
        io: &mut Io,
        t: &SshTarget,
        h: &mut Handle<Client>,
        prefix: &str,
    ) -> Result<bool, Fail> {
        let source = self
            .cfg
            .agent_override
            .clone()
            .unwrap_or(AgentSource::Platform);
        let mut agent = match connect_agent(&source).await {
            Ok(a) => a,
            Err(m) => {
                io.line(&format!("{prefix}{m}")).await;
                return Ok(false);
            }
        };
        let ids = match agent.request_identities().await {
            Ok(ids) => ids,
            Err(e) => {
                io.line(&format!("{prefix}The SSH agent did not answer: {e}"))
                    .await;
                return Ok(false);
            }
        };
        if ids.is_empty() {
            io.line(&format!("{prefix}The SSH agent has no keys loaded."))
                .await;
            return Ok(false);
        }
        let rsa_hash = h.best_supported_rsa_hash().await.ok().flatten().flatten();
        for id in ids {
            let public = id.public_key().into_owned();
            let hash = match public.algorithm() {
                Algorithm::Rsa { .. } => rsa_hash,
                _ => None,
            };
            match io
                .race(h.authenticate_publickey_with(&t.username, public, hash, &mut agent))
                .await?
            {
                Ok(r) if r.success() => return Ok(true),
                Ok(_) => {}
                Err(e) => io.line(&format!("{prefix}Agent signing failed: {e}")).await,
            }
        }
        io.line(&format!(
            "{prefix}The server accepted none of the agent's keys."
        ))
        .await;
        Ok(false)
    }

    /// Connect and authenticate every hop, then the target.
    async fn connect_all(&self, io: &mut Io) -> Result<Vec<Hop>, Fail> {
        let mut hops: Vec<Hop> = Vec::new();
        let chain: Vec<(&SshTarget, bool)> = self
            .cfg
            .jumps
            .iter()
            .map(|j| (j, true))
            .chain(std::iter::once((&self.cfg.target, false)))
            .collect();
        for (t, is_jump) in chain {
            let (err_prefix, prompt_prefix) = if is_jump {
                let who = format!("jump host {} ({})", t.name, hostport(&t.host, t.port));
                (format!("{who}: "), format!("[{who}] "))
            } else {
                (String::new(), String::new())
            };
            io.step_label = if is_jump {
                format!("jump host {} ({})", t.name, hostport(&t.host, t.port))
            } else {
                hostport(&t.host, t.port)
            };
            io.step_limit = self.cfg.connect_timeout + Duration::from_secs(1);
            let (mut hop, state) = self.connect_hop(io, t, hops.last(), &err_prefix).await?;
            // Decide on an unknown key before any credential is sent.
            let pending = state.lock().pending.clone();
            if let Some((alg, fp)) = pending {
                use facterm_core::known_hosts::{HostKeyPolicy, is_yes};
                match self.cfg.host_key_policy {
                    HostKeyPolicy::AcceptNew => {}
                    HostKeyPolicy::Strict => {
                        let _ = hop
                            .handle
                            .disconnect(Disconnect::ByApplication, "", "en")
                            .await;
                        return Err(Fail::Msg(format!(
                            "{err_prefix}The host key of {} is not in the known-hosts list and strict checking is on ({alg} {fp}). Trust it in Settings → SSH, or change the host-key policy.",
                            hostport(&t.host, t.port)
                        )));
                    }
                    HostKeyPolicy::Ask => {
                        let q = format!(
                            "{prompt_prefix}The authenticity of {} can't be established.\r\n{alg} key fingerprint is {fp}.\r\nTrust this key and continue (yes/no)? ",
                            hostport(&t.host, t.port)
                        );
                        let a = io.prompt(&q, true).await?;
                        if !is_yes(&a) {
                            let _ = hop
                                .handle
                                .disconnect(Disconnect::ByApplication, "", "en")
                                .await;
                            return Err(Fail::Msg(format!(
                                "{err_prefix}Host key not trusted; nothing was sent to {}.",
                                hostport(&t.host, t.port)
                            )));
                        }
                        state.lock().pending = None;
                        self.host_keys.trust(&t.host, t.port, &alg, &fp);
                        io.out(format!(
                            "\x1b[33m{prompt_prefix}Host key trusted: {fp}\x1b[0m\r\n"
                        ))
                        .await;
                    }
                }
            }
            io.step_limit = self.cfg.auth_timeout;
            // Prompts and notes carry "[jump host …] "; a failure is reported
            // once, with the "jump host …: " prefix.
            self.authenticate(io, t, &mut hop.handle, &prompt_prefix)
                .await
                .map_err(|f| match f {
                    Fail::Msg(m) => Fail::Msg(format!(
                        "{err_prefix}{}",
                        m.strip_prefix(prompt_prefix.as_str()).unwrap_or(&m)
                    )),
                    other => other,
                })?;
            let pending = state.lock().pending.take();
            if let Some((alg, fp)) = pending {
                self.host_keys.trust(&t.host, t.port, &alg, &fp);
                io.out(format!(
                    "\x1b[33m{prompt_prefix}New host key trusted on first use: {fp}\x1b[0m\r\n"
                ))
                .await;
            }
            hops.push(hop);
        }
        Ok(hops)
    }

    async fn session(&self, io: &mut Io) -> Result<(), Fail> {
        let t = &self.cfg.target;
        let via = self
            .cfg
            .jumps
            .iter()
            .map(|j| hostport(&j.host, j.port))
            .collect::<Vec<_>>();
        let via = if via.is_empty() {
            String::new()
        } else {
            format!(" via {}", via.join(" → "))
        };
        io.out(format!(
            "\x1b[2mConnecting to {}@{}{via} …\x1b[0m\r\n",
            t.username,
            hostport(&t.host, t.port)
        ))
        .await;
        let mut hops = self.connect_all(io).await?;
        let Some(target) = hops.pop() else {
            return Err(Fail::Msg("No host to connect to.".into()));
        };
        let target = Arc::new(target.handle);
        let failed = |e: russh::Error| Fail::Msg(describe(&e, t));
        let ch = io
            .race(target.channel_open_session())
            .await?
            .map_err(failed)?;
        let s = io.size.clamped();
        io.race(ch.request_pty(
            false,
            "xterm-256color",
            u32::from(s.cols),
            u32::from(s.rows),
            u32::from(s.px_w),
            u32::from(s.px_h),
            &[],
        ))
        .await?
        .map_err(failed)?;
        // Like OpenSSH's default `SendEnv LANG`: servers that accept it give
        // the shell a UTF-8 locale; others ignore it (no reply requested).
        if let Some(lang) = crate::local::session_lang() {
            let _ = io.race(ch.set_env(false, "LANG", lang)).await;
        }
        if self.cfg.agent_forwarding
            && let Err(e) = io.race(ch.agent_forward(true)).await?
        {
            io.line(&format!("\x1b[33mAgent forwarding was refused: {e}\x1b[0m"))
                .await;
        }
        io.race(ch.request_shell(true)).await?.map_err(failed)?;
        let _ = io.ev.send(Event::State(ConnState::Connected)).await;
        let tunnels = forward::TunnelManager::new(
            Arc::downgrade(&target),
            tokio::runtime::Handle::current(),
            self.routes.clone(),
        );
        for fw in self.cfg.forwards.iter().filter(|f| f.auto_start) {
            use facterm_core::tunnel::TunnelControl;
            tunnels.start(fw.clone());
        }
        let _ = io
            .ev
            .send(Event::Tunnels(facterm_core::tunnel::Tunnels(
                tunnels.clone(),
            )))
            .await;
        let _ = io
            .ev
            .send(Event::Files(Files(Arc::new(SftpBackend::new(
                sftp_opener(Arc::downgrade(&target)),
            )))))
            .await;

        let (mut rd, wr) = ch.split();
        while let Some(b) = io.typed_ahead.pop_front() {
            let _ = wr.data(&b[..]).await;
        }
        let mut ended_cleanly = false;
        let mut closed_by_user = false;
        loop {
            tokio::select! {
                msg = io.ctl.recv() => match msg {
                    Some(Control::Input(b)) => {
                        if wr.data(&b[..]).await.is_err() {
                            break;
                        }
                    }
                    Some(Control::Resize(s)) => {
                        let s = s.clamped();
                        io.size = s;
                        let _ = wr
                            .window_change(u32::from(s.cols), u32::from(s.rows), u32::from(s.px_w), u32::from(s.px_h))
                            .await;
                    }
                    Some(Control::Break) => {}
                    Some(Control::Close) | None => {
                        closed_by_user = true;
                        break;
                    }
                },
                m = rd.wait() => match m {
                    Some(ChannelMsg::Data { data }) => io.out(data.to_vec()).await,
                    Some(ChannelMsg::ExtendedData { data, .. }) => io.out(data.to_vec()).await,
                    Some(ChannelMsg::Eof | ChannelMsg::Close | ChannelMsg::ExitStatus { .. }) => {
                        ended_cleanly = true;
                        // Keep reading until the channel is gone so trailing output arrives.
                    }
                    Some(_) => {}
                    None => break,
                },
            }
        }
        tunnels.stop_all();
        let _ = wr.close().await;
        let _ = target.disconnect(Disconnect::ByApplication, "", "en").await;
        for hop in hops.iter().rev() {
            let _ = hop
                .handle
                .disconnect(Disconnect::ByApplication, "", "en")
                .await;
        }
        if closed_by_user || ended_cleanly {
            Ok(())
        } else {
            Err(Fail::Msg("The connection was lost.".into()))
        }
    }
}

/// Opens an `sftp` subsystem channel while the session is alive.
fn sftp_opener(handle: std::sync::Weak<Handle<Client>>) -> crate::sftp::Opener {
    Box::new(move || {
        let handle = handle.clone();
        Box::pin(async move {
            let h = handle
                .upgrade()
                .ok_or_else(|| "The SSH session has ended.".to_string())?;
            let ch = h
                .channel_open_session()
                .await
                .map_err(|e| format!("Could not open the file view: {e}"))?;
            ch.request_subsystem(true, "sftp")
                .await
                .map_err(|e| format!("The server has no SFTP: {e}"))?;
            Ok(ch.into_stream())
        })
    })
}

#[async_trait::async_trait]
impl Transport for SshTransport {
    async fn run(
        self: Box<Self>,
        size: TermSize,
        ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    ) {
        let _ = ev.send(Event::State(ConnState::Connecting)).await;
        let mut io = Io {
            ctl,
            ev: ev.clone(),
            size,
            typed_ahead: Default::default(),
            step_limit: self.cfg.auth_timeout.max(self.cfg.connect_timeout),
            step_label: String::new(),
            prompter: None,
            headless: false,
        };
        let error = match self.session(&mut io).await {
            Ok(()) | Err(Fail::Closed) => None,
            Err(Fail::Msg(m)) => {
                io.out(format!("\r\n\x1b[31m{m}\x1b[0m\r\n")).await;
                Some(m)
            }
        };
        let _ = ev.send(Event::Exited { error }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_key_fingerprint_matches_openssh() {
        let key = russh::keys::PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let public = key.public_key();
        let ours = fingerprint(&public.to_bytes().unwrap());
        let theirs = public.fingerprint(russh::keys::HashAlg::Sha256).to_string();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn dsa_only_server_gets_the_dsa_message() {
        let e = russh::Error::NoCommonAlgo {
            kind: AlgorithmKind::Key,
            ours: vec!["ssh-ed25519".into()],
            theirs: vec!["ssh-dss".into()],
        };
        let m = describe(&e, &SshTarget::default());
        assert!(m.contains("only offers DSA"), "{m}");
    }

    #[test]
    fn no_common_cipher_suggests_legacy_unless_on() {
        let e = russh::Error::NoCommonAlgo {
            kind: AlgorithmKind::Cipher,
            ours: vec![],
            theirs: vec!["aes128-cbc".into()],
        };
        let mut t = SshTarget::default();
        assert!(describe(&e, &t).contains("Allow legacy algorithms"));
        t.legacy = true;
        assert!(!describe(&e, &t).contains("Allow legacy algorithms"));
    }

    #[test]
    fn ipv6_hostport_is_bracketed() {
        assert_eq!(hostport("::1", 22), "[::1]:22");
        assert_eq!(hostport("h", 22), "h:22");
    }
}
