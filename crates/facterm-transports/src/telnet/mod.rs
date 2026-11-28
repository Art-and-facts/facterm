//! Telnet sessions: TCP (or a proxy) plus the RFC 854 state machine.

pub mod proto;

use crate::proxy::ProxyTarget;
use facterm_core::profile::Newline;
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct TelnetConfig {
    pub host: String,
    pub port: u16,
    pub newline: Newline,
    /// Zero disables the IAC NOP keepalive.
    pub keepalive: Duration,
    pub connect_timeout: Duration,
    pub proxy: Option<ProxyTarget>,
}

impl TelnetConfig {
    pub fn new(host: &str, port: u16) -> TelnetConfig {
        TelnetConfig {
            host: host.to_string(),
            port,
            newline: Newline::CrLf,
            keepalive: Duration::from_secs(60),
            connect_timeout: Duration::from_secs(20),
            proxy: None,
        }
    }
}

pub struct TelnetTransport {
    cfg: TelnetConfig,
}

impl TelnetTransport {
    pub fn new(cfg: TelnetConfig) -> TelnetTransport {
        TelnetTransport { cfg }
    }
}

fn hostport(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[async_trait::async_trait]
impl Transport for TelnetTransport {
    async fn run(
        self: Box<Self>,
        size: TermSize,
        mut ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    ) {
        let cfg = self.cfg;
        let _ = ev.send(Event::State(ConnState::Connecting)).await;
        let target = hostport(&cfg.host, cfg.port);
        let _ = ev
            .send(Event::Output(
                format!("\x1b[2mConnecting to {target} (telnet) …\x1b[0m\r\n").into_bytes(),
            ))
            .await;
        let connect = crate::proxy::connect(
            &cfg.host,
            cfg.port,
            cfg.proxy.as_ref(),
            "",
            cfg.connect_timeout,
        );
        // Close while connecting ends quietly.
        let stream = tokio::select! {
            r = connect => r,
            _ = async {
                loop {
                    match ctl.recv().await {
                        Some(Control::Close) | None => break,
                        _ => {}
                    }
                }
            } => {
                let _ = ev.send(Event::Exited { error: None }).await;
                return;
            }
        };
        let stream = match stream {
            Ok(s) => s,
            Err(e) => {
                let _ = ev
                    .send(Event::Output(
                        format!("\r\n\x1b[31m{e}\x1b[0m\r\n").into_bytes(),
                    ))
                    .await;
                let _ = ev.send(Event::Exited { error: Some(e) }).await;
                return;
            }
        };
        let _ = ev.send(Event::State(ConnState::Connected)).await;
        let (mut rd, mut wr) = tokio::io::split(stream);
        let mut tn = proto::Telnet::new(cfg.newline);
        let s = size.clamped();
        tn.resize(s.cols, s.rows);
        let mut keepalive = tokio::time::interval(if cfg.keepalive.is_zero() {
            Duration::from_secs(3600 * 24)
        } else {
            cfg.keepalive
        });
        keepalive.tick().await;
        let mut buf = vec![0u8; 16 * 1024];
        let error = loop {
            tokio::select! {
                n = rd.read(&mut buf) => match n {
                    Ok(0) => break None,
                    Ok(n) => {
                        let (data, replies) = tn.feed(&buf[..n]);
                        if !replies.is_empty() && wr.write_all(&replies).await.is_err() {
                            break Some(format!("Connection to {target} lost."));
                        }
                        if !data.is_empty() {
                            let _ = ev.send(Event::Output(data)).await;
                        }
                    }
                    Err(e) => break Some(format!("Connection to {target} lost: {e}")),
                },
                msg = ctl.recv() => {
                    let out = match msg {
                        Some(Control::Input(b)) => {
                            let echo = tn.local_echo(&b);
                            if !echo.is_empty() {
                                let _ = ev.send(Event::Output(echo)).await;
                            }
                            tn.encode_input(&b)
                        }
                        Some(Control::Resize(s)) => {
                            let s = s.clamped();
                            tn.resize(s.cols, s.rows)
                        }
                        Some(Control::Break) => vec![proto::IAC, proto::BRK],
                        Some(Control::Close) | None => break None,
                    };
                    if !out.is_empty() && wr.write_all(&out).await.is_err() {
                        break Some(format!("Connection to {target} lost."));
                    }
                }
                _ = keepalive.tick(), if !cfg.keepalive.is_zero() => {
                    if wr.write_all(&[proto::IAC, proto::NOP]).await.is_err() {
                        break Some(format!("Connection to {target} lost (keepalive)."));
                    }
                }
            }
        };
        let _ = wr.shutdown().await;
        if let Some(e) = &error {
            let _ = ev
                .send(Event::Output(
                    format!("\r\n\x1b[31m{e}\x1b[0m\r\n").into_bytes(),
                ))
                .await;
        }
        let _ = ev.send(Event::Exited { error }).await;
    }
}
