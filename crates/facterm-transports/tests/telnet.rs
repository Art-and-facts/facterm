mod support;

use facterm_core::transport::{Control, Event, TermSize, Transport};
use facterm_transports::telnet::proto::*;
use facterm_transports::telnet::{TelnetConfig, TelnetTransport};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// A tiny Telnet server: asks for NAWS, TTYPE, offers ECHO+SGA, then reports
/// what it sees as text lines ("naws:WxH", "ttype:…", "brk", "got:<line>").
async fn server() -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                s.write_all(&[
                    IAC, DO, NAWS, IAC, DO, TTYPE, IAC, WILL, ECHO, IAC, WILL, SGA,
                ])
                .await
                .unwrap();
                let mut line = Vec::new();
                let mut buf = [0u8; 1024];
                let mut pending: Vec<u8> = Vec::new();
                loop {
                    let n = match s.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    pending.extend_from_slice(&buf[..n]);
                    let mut i = 0;
                    let mut out = Vec::new();
                    while i < pending.len() {
                        let b = pending[i];
                        if b == IAC {
                            if i + 1 >= pending.len() {
                                break;
                            }
                            match pending[i + 1] {
                                WILL if pending.get(i + 2) == Some(&TTYPE) => {
                                    out.extend_from_slice(&[IAC, SB, TTYPE, 1, IAC, SE]);
                                    i += 3;
                                }
                                WILL | WONT | DO | DONT => {
                                    if i + 2 >= pending.len() {
                                        break;
                                    }
                                    i += 3;
                                }
                                SB => {
                                    let Some(end) =
                                        pending[i..].windows(2).position(|w| w == [IAC, SE])
                                    else {
                                        break;
                                    };
                                    let body = pending[i + 2..i + end].to_vec();
                                    if body.first() == Some(&NAWS) {
                                        let raw: Vec<u8> = {
                                            let mut v = Vec::new();
                                            let mut k = 1;
                                            while k < body.len() {
                                                v.push(body[k]);
                                                if body[k] == IAC {
                                                    k += 1;
                                                }
                                                k += 1;
                                            }
                                            v
                                        };
                                        let w = u16::from_be_bytes([raw[0], raw[1]]);
                                        let h = u16::from_be_bytes([raw[2], raw[3]]);
                                        out.extend_from_slice(
                                            format!("naws:{w}x{h}\r\n").as_bytes(),
                                        );
                                    } else if body.first() == Some(&TTYPE) {
                                        out.extend_from_slice(
                                            format!(
                                                "ttype:{}\r\n",
                                                String::from_utf8_lossy(&body[2..])
                                            )
                                            .as_bytes(),
                                        );
                                    }
                                    i += end + 2;
                                }
                                BRK => {
                                    out.extend_from_slice(b"brk\r\n");
                                    i += 2;
                                }
                                IAC => {
                                    line.push(0xFF);
                                    i += 2;
                                }
                                _ => i += 2,
                            }
                            continue;
                        }
                        if b == b'\r' {
                            let mode = match pending.get(i + 1) {
                                Some(b'\n') => "crlf",
                                Some(0) => "crnul",
                                _ => break,
                            };
                            let text = String::from_utf8_lossy(&line).into_owned();
                            if text == "quit" {
                                return;
                            }
                            out.extend_from_slice(format!("got:{text} ({mode})\r\n").as_bytes());
                            if text == "bin" {
                                out.extend_from_slice(&[1, IAC, IAC, 2, b'\r', b'\n']);
                            }
                            line.clear();
                            i += 2;
                            continue;
                        }
                        line.push(b);
                        i += 1;
                    }
                    pending.drain(..i);
                    if !out.is_empty() {
                        s.write_all(&out).await.unwrap();
                    }
                }
            });
        }
    });
    a
}

struct Run {
    ctl: mpsc::UnboundedSender<Control>,
    ev: mpsc::Receiver<Event>,
    seen: Vec<u8>,
}

fn start(cfg: TelnetConfig) -> Run {
    let (ctl, ctl_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev) = mpsc::channel(256);
    let t: Box<dyn Transport> = Box::new(TelnetTransport::new(cfg));
    tokio::spawn(t.run(TermSize::new(80, 24), ctl_rx, ev_tx));
    Run {
        ctl,
        ev,
        seen: Vec::new(),
    }
}

impl Run {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen).into_owned()
    }
    async fn found(&mut self, needle: &str) {
        let end = tokio::time::Instant::now() + Duration::from_secs(10);
        while !self.text().contains(needle) {
            match tokio::time::timeout_at(end, self.ev.recv()).await {
                Ok(Some(Event::Output(b))) => self.seen.extend(b),
                Ok(Some(_)) => {}
                other => panic!(
                    "waiting for {needle:?} ({other:?}); output: {}",
                    self.text()
                ),
            }
        }
    }
    async fn exit(&mut self) -> Option<String> {
        let end = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            match tokio::time::timeout_at(end, self.ev.recv()).await {
                Ok(Some(Event::Exited { error })) => return error,
                Ok(Some(Event::Output(b))) => self.seen.extend(b),
                Ok(Some(_)) => {}
                other => panic!("no exit ({other:?}); output: {}", self.text()),
            }
        }
    }
    fn send(&self, s: &[u8]) {
        self.ctl.send(Control::Input(s.to_vec())).unwrap();
    }
}

fn cfg(a: SocketAddr) -> TelnetConfig {
    TelnetConfig::new(&a.ip().to_string(), a.port())
}

#[tokio::test(flavor = "multi_thread")]
async fn telnet_echo_session_with_negotiation() {
    let mut r = start(cfg(server().await));
    r.found("naws:80x24").await;
    r.found("ttype:XTERM-256COLOR").await;
    r.send(b"show ver\r");
    r.found("got:show ver (crlf)").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_ff_in_data_is_kept() {
    let mut r = start(cfg(server().await));
    r.found("naws:").await;
    r.send(b"bin\r");
    r.found("got:bin").await;
    r.found("\x02").await;
    assert!(r.seen.windows(3).any(|w| w == [1, 0xFF, 2]), "{:?}", r.seen);
}

#[tokio::test(flavor = "multi_thread")]
async fn typed_ff_reaches_server_escaped() {
    let mut r = start(cfg(server().await));
    r.found("naws:").await;
    r.send(&[b'a', 0xFF, b'b', b'\r']);
    r.found("got:a\u{fffd}b").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_sends_naws() {
    let mut r = start(cfg(server().await));
    r.found("naws:80x24").await;
    r.ctl.send(Control::Resize(TermSize::new(132, 43))).unwrap();
    r.found("naws:132x43").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn break_sends_iac_brk() {
    let mut r = start(cfg(server().await));
    r.found("naws:").await;
    r.ctl.send(Control::Break).unwrap();
    r.found("brk").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cr_nul_mode_on_the_wire() {
    let mut c = cfg(server().await);
    c.newline = facterm_core::profile::Newline::CrNul;
    let mut r = start(c);
    r.found("naws:").await;
    r.send(b"x\r");
    r.found("got:x (crnul)").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_close_ends() {
    let mut r = start(cfg(server().await));
    r.found("naws:").await;
    r.send(b"quit\r");
    assert_eq!(r.exit().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_errors() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut r = start(cfg(closed));
    let e = r.exit().await.expect("error");
    assert!(e.contains(&closed.port().to_string()), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn telnet_through_socks5() {
    let srv = server().await;
    let p = support::socks5_proxy().await;
    let mut c = cfg(srv);
    c.proxy = Some(facterm_transports::proxy::ProxyTarget {
        kind: facterm_core::profile::ProxyKind::Socks5,
        host: p.ip().to_string(),
        port: p.port(),
        ..Default::default()
    });
    let mut r = start(c);
    r.found("naws:80x24").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn echoes_locally_when_the_server_does_not() {
    // A plain TCP service (like SMTP on port 25): no negotiation, no echo.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        s.write_all(b"220 mail ready\r\n").await.unwrap();
        let mut b = [0u8; 64];
        let _ = s.read(&mut b).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let mut r = start(cfg(a));
    r.found("220 mail ready").await;
    r.send(b"HELO x\r");
    r.found("HELO x\r\n").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_local_echo_when_the_server_echoes() {
    let mut r = start(cfg(server().await));
    r.found("naws:").await;
    r.send(b"zzq\r");
    r.found("got:zzq").await;
    assert_eq!(r.text().matches("zzq").count(), 1, "{}", r.text());
}
