//! In-process SSH server for integration tests (russh::server on 127.0.0.1:0).
#![allow(dead_code)]

use facterm_core::known_hosts::{HostCheck, KnownHosts};
use facterm_core::transport::{Control, Event, TermSize, Transport};
use facterm_transports::ssh::{HostKeys, SshConfig, SshTarget, SshTransport};
use parking_lot::Mutex;
use russh::keys::{PrivateKey, PublicKey};
use russh::server::{Auth, Msg, Response, Server as _, Session};
use russh::{Channel, ChannelId};
use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[derive(Clone)]
pub struct ServerOpts {
    pub host_key: PrivateKey,
    pub password: Option<String>,
    pub client_key: Option<PublicKey>,
    /// Keyboard-interactive questions `(prompt, echo, expected answer)`.
    pub kbd: Vec<(String, bool, String)>,
    /// Drop the connection when a password arrives.
    pub drop_on_auth: bool,
    /// Never answer a password attempt.
    pub stall_on_auth: bool,
    /// Serve the SFTP subsystem from this folder.
    pub sftp_root: Option<PathBuf>,
}

impl ServerOpts {
    pub fn password(pw: &str) -> ServerOpts {
        ServerOpts {
            host_key: random_key(),
            password: Some(pw.to_string()),
            client_key: None,
            kbd: Vec::new(),
            drop_on_auth: false,
            stall_on_auth: false,
            sftp_root: None,
        }
    }
}

pub fn random_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap()
}

pub struct TestServer {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    pub async fn start(opts: ServerOpts) -> TestServer {
        let config = Arc::new(russh::server::Config {
            keys: vec![opts.host_key.clone()],
            auth_rejection_time: Duration::from_millis(10),
            auth_rejection_time_initial: Some(Duration::from_millis(0)),
            inactivity_timeout: Some(Duration::from_secs(60)),
            ..Default::default()
        });
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let mut srv = Srv {
            opts: Arc::new(opts),
            channels: Default::default(),
            shells: Default::default(),
            line: Vec::new(),
        };
        let task = tokio::spawn(async move {
            let _ = srv.run_on_socket(config, &socket).await;
        });
        TestServer { addr, task }
    }
}

#[derive(Clone)]
struct Srv {
    opts: Arc<ServerOpts>,
    channels: Arc<Mutex<HashMap<ChannelId, Channel<Msg>>>>,
    shells: Arc<Mutex<std::collections::HashSet<ChannelId>>>,
    line: Vec<u8>,
}

impl russh::server::Server for Srv {
    type Handler = Srv;
    fn new_client(&mut self, _: Option<SocketAddr>) -> Srv {
        Srv {
            opts: self.opts.clone(),
            channels: Default::default(),
            shells: Default::default(),
            line: Vec::new(),
        }
    }
}

impl russh::server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        if self.opts.drop_on_auth {
            return Err(russh::Error::Disconnect);
        }
        if self.opts.stall_on_auth {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
        Ok(match &self.opts.password {
            Some(p) if p == password => Auth::Accept,
            _ => Auth::reject(),
        })
    }

    async fn auth_publickey_offered(
        &mut self,
        _user: &str,
        offer: russh::server::PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(match &self.opts.client_key {
            Some(k) if k.key_data() == offer.public_key.key_data() => Auth::Accept,
            _ => Auth::reject(),
        })
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(match &self.opts.client_key {
            Some(k) if k.key_data() == key.public_key.key_data() => Auth::Accept,
            _ => Auth::reject(),
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        if self.opts.kbd.is_empty() {
            return Ok(Auth::reject());
        }
        match response {
            None => Ok(Auth::Partial {
                name: Cow::Borrowed("test"),
                instructions: Cow::Borrowed("Answer the questions."),
                prompts: Cow::Owned(
                    self.opts
                        .kbd
                        .iter()
                        .map(|(p, e, _)| (Cow::Owned(p.clone()), *e))
                        .collect(),
                ),
            }),
            Some(answers) => {
                let got: Vec<String> = answers
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .collect();
                let want: Vec<String> = self.opts.kbd.iter().map(|(_, _, a)| a.clone()).collect();
                Ok(if got == want {
                    Auth::Accept
                } else {
                    Auth::reject()
                })
            }
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _orig: &str,
        _orig_port: u32,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let target = format!("{host}:{port}");
        match tokio::net::TcpStream::connect(&target).await {
            Ok(mut tcp) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
                });
            }
            Err(_) => {
                reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // A tiny "shell": `fail` exits 3 with stderr, `big N` prints N bytes,
        // anything else is echoed back.
        let cmd = String::from_utf8_lossy(data).into_owned();
        session.channel_success(channel)?;
        if cmd == "fail" {
            session.extended_data(channel, 1, b"boom\n".to_vec())?;
            session.exit_status_request(channel, 3)?;
        } else if let Some(n) = cmd.strip_prefix("big ") {
            let n: usize = n.parse().unwrap_or(0);
            session.data(channel, vec![b'x'; n])?;
            session.exit_status_request(channel, 0)?;
        } else {
            session.data(channel, format!("exec:{cmd}\n").into_bytes())?;
            session.exit_status_request(channel, 0)?;
        }
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", *port as u16)).await else {
            return Ok(false);
        };
        let Ok(local) = listener.local_addr() else {
            return Ok(false);
        };
        *port = u32::from(local.port());
        let handle = session.handle();
        let (address, bound) = (address.to_string(), *port);
        tokio::spawn(async move {
            while let Ok((mut sock, peer)) = listener.accept().await {
                let handle = handle.clone();
                let address = address.clone();
                tokio::spawn(async move {
                    if let Ok(ch) = handle
                        .channel_open_forwarded_tcpip(
                            address,
                            bound,
                            peer.ip().to_string(),
                            u32::from(peer.port()),
                        )
                        .await
                    {
                        let mut stream = ch.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
                    }
                });
            }
        });
        Ok(true)
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _pw: u32,
        _ph: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(
            channel,
            format!("pty:{term}:{cols}x{rows}\r\n").into_bytes(),
        )?;
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.shells.lock().insert(channel);
        session.data(channel, b"ready$ ".to_vec())?;
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        cols: u32,
        rows: u32,
        _pw: u32,
        _ph: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, format!("size:{cols}x{rows}\r\n").into_bytes())?;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let ch = self.channels.lock().remove(&channel);
        match (name, ch, self.opts.sftp_root.clone()) {
            ("sftp", Some(ch), Some(root)) => {
                session.channel_success(channel)?;
                tokio::spawn(crate::support::sftp::serve(ch.into_stream(), root));
            }
            _ => session.channel_failure(channel)?,
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // Only the echo shell answers; forwarded and SFTP channels carry
        // their own streams.
        if !self.shells.lock().contains(&channel) {
            return Ok(());
        }
        for &b in data {
            if b == b'\r' || b == b'\n' {
                let line = String::from_utf8_lossy(&self.line).into_owned();
                self.line.clear();
                match line.as_str() {
                    "" => {}
                    "utf8split" => {
                        session.data(channel, vec![0xC3])?;
                        session.data(channel, vec![0xA9])?;
                    }
                    "exit" => {
                        session.exit_status_request(channel, 0)?;
                        session.eof(channel)?;
                        session.close(channel)?;
                    }
                    _ => session.data(channel, format!("got:{line}\r\n").into_bytes())?,
                }
            } else {
                self.line.push(b);
            }
        }
        Ok(())
    }
}

pub mod sftp;

// ------------------------------------------------------------- client side

#[derive(Default)]
pub struct MemHostKeys {
    pub inner: Mutex<KnownHosts>,
    pub trust_calls: Mutex<Vec<(String, u16)>>,
}

impl HostKeys for MemHostKeys {
    fn check(&self, host: &str, port: u16, fp: &str) -> HostCheck {
        self.inner.lock().check(host, port, fp)
    }
    fn trust(&self, host: &str, port: u16, alg: &str, fp: &str) {
        self.trust_calls.lock().push((host.to_string(), port));
        self.inner.lock().trust(host, port, alg, fp);
    }
}

pub fn target(addr: SocketAddr, user: &str) -> SshTarget {
    SshTarget {
        name: format!("test-{}", addr.port()),
        host: addr.ip().to_string(),
        port: addr.port(),
        username: user.to_string(),
        ..SshTarget::default()
    }
}

pub fn config(target: SshTarget) -> SshConfig {
    SshConfig {
        target,
        jumps: Vec::new(),
        keepalive: Duration::from_secs(15),
        connect_timeout: Duration::from_secs(10),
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

pub struct Running {
    pub ctl: mpsc::UnboundedSender<Control>,
    pub ev: mpsc::Receiver<Event>,
    pub task: JoinHandle<()>,
    pub seen: Vec<u8>,
    pub connected: bool,
    pub files: Option<facterm_core::files::Files>,
    pub tunnels: Option<facterm_core::tunnel::Tunnels>,
}

pub fn start(cfg: SshConfig, keys: Arc<dyn HostKeys>) -> Running {
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::channel(256);
    let t: Box<dyn Transport> = Box::new(SshTransport::new(cfg, keys));
    let task = tokio::spawn(t.run(TermSize::new(80, 24), ctl_rx, ev_tx));
    Running {
        ctl: ctl_tx,
        ev: ev_rx,
        task,
        seen: Vec::new(),
        connected: false,
        files: None,
        tunnels: None,
    }
}

pub enum Waited {
    Found,
    Exited(Option<String>),
    Timeout,
}

impl Running {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen).into_owned()
    }

    pub fn send(&self, s: &str) {
        self.ctl
            .send(Control::Input(s.as_bytes().to_vec()))
            .unwrap();
    }

    /// Wait until output contains `needle` (or the session exits).
    pub async fn wait_for(&mut self, needle: &str, secs: u64) -> Waited {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            if self.text().contains(needle) {
                return Waited::Found;
            }
            match tokio::time::timeout_at(deadline, self.ev.recv()).await {
                Ok(Some(Event::Output(b))) => self.seen.extend_from_slice(&b),
                Ok(Some(Event::State(facterm_core::transport::ConnState::Connected))) => {
                    self.connected = true
                }
                Ok(Some(Event::Files(f))) => self.files = Some(f),
                Ok(Some(Event::Tunnels(t))) => self.tunnels = Some(t),
                Ok(Some(Event::Exited { error })) => return Waited::Exited(error),
                Ok(Some(_)) => {}
                Ok(None) => return Waited::Exited(None),
                Err(_) => return Waited::Timeout,
            }
        }
    }

    pub async fn found(&mut self, needle: &str) {
        match self.wait_for(needle, 15).await {
            Waited::Found => {}
            Waited::Exited(e) => {
                panic!("exited ({e:?}) before {needle:?}; output: {}", self.text())
            }
            Waited::Timeout => panic!("timed out waiting for {needle:?}; output: {}", self.text()),
        }
    }

    /// Wait until `needle` has appeared `n` times.
    pub async fn found_times(&mut self, needle: &str, n: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while self.text().matches(needle).count() < n {
            match tokio::time::timeout_at(deadline, self.ev.recv()).await {
                Ok(Some(Event::Output(b))) => self.seen.extend_from_slice(&b),
                Ok(Some(_)) => {}
                _ => panic!("waiting for {n}× {needle:?}; output: {}", self.text()),
            }
        }
    }

    /// Wait for Exited and return its error.
    pub async fn exit_error(&mut self, secs: u64) -> Option<String> {
        match self.wait_for("\u{0}never\u{0}", secs).await {
            Waited::Exited(e) => e,
            Waited::Found => unreachable!(),
            Waited::Timeout => panic!("no exit within {secs}s; output: {}", self.text()),
        }
    }
}

/// A no-auth SOCKS5 proxy (IPv4 targets), for proxy tests.
pub async fn socks5_proxy() -> SocketAddr {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut b = [0u8; 2];
                s.read_exact(&mut b).await.unwrap();
                let mut m = vec![0u8; b[1] as usize];
                s.read_exact(&mut m).await.unwrap();
                s.write_all(&[5, 0]).await.unwrap();
                let mut r = [0u8; 10];
                s.read_exact(&mut r).await.unwrap();
                assert_eq!(r[3], 1, "test proxy handles IPv4 only");
                let ip = std::net::Ipv4Addr::new(r[4], r[5], r[6], r[7]);
                let port = u16::from_be_bytes([r[8], r[9]]);
                let mut up = tokio::net::TcpStream::connect((ip, port)).await.unwrap();
                s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            });
        }
    });
    a
}
