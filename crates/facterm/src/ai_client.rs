//! The one place facterm talks HTTP: AI provider requests, blocking (run on
//! a worker thread), over rustls with ring.

use facterm_core::ai::{AiConfig, HttpReq, map_error, parse_reply};
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(60);
/// Replies larger than this are refused (providers answer in kilobytes).
const MAX_REPLY: u64 = 8 * 1024 * 1024;

/// Send `req` and return the reply text, or a readable error. Error
/// messages never include the URL or headers (they can hold the key).
pub fn send(req: &HttpReq, cfg: &AiConfig, timeout: Duration) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .user_agent("facterm")
        // The OS trust store, so TLS-inspecting corporate proxies work.
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut r = agent.post(&req.url);
    for (k, v) in &req.headers {
        r = r.header(k, v);
    }
    let body = serde_json::to_vec(&req.body).map_err(|e| e.to_string())?;
    let model = cfg.model();
    let base = cfg.base_url.as_deref();
    let mut resp = match r.send(&body[..]) {
        Ok(resp) => resp,
        Err(ureq::Error::Timeout(_)) => return Err(timeout_message(cfg, timeout)),
        Err(e) if is_tls(&e) => return Err(tls_message(cfg)),
        Err(_) => return Err(map_error(cfg.provider, base, &model, None, "")),
    };
    let status = resp.status().as_u16();
    let text = match resp
        .body_mut()
        .with_config()
        .limit(MAX_REPLY)
        .read_to_string()
    {
        Ok(t) => t,
        Err(ureq::Error::Timeout(_)) => return Err(timeout_message(cfg, timeout)),
        Err(_) => String::new(),
    };
    if !(200..300).contains(&status) {
        return Err(map_error(cfg.provider, base, &model, Some(status), &text));
    }
    parse_reply(cfg.provider, &text)
}

fn is_tls(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::TlsRequired => true,
        // rustls reports handshake failures through the stream as InvalidData.
        ureq::Error::Io(io) => io.kind() == std::io::ErrorKind::InvalidData,
        _ => false,
    }
}

fn tls_message(cfg: &AiConfig) -> String {
    format!(
        "Could not make a secure connection to {}: its certificate is not trusted by this computer (a corporate proxy, or the wrong address?).",
        cfg.provider.label()
    )
}

fn timeout_message(cfg: &AiConfig, timeout: Duration) -> String {
    format!(
        "{} did not answer within {} seconds. Try again, or choose a faster model.",
        cfg.provider.label(),
        timeout.as_secs().max(1)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::ai::{ChatMsg, Provider, build_chat};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Serve one canned HTTP response per connection, `n` times.
    fn serve(responses: Vec<(u16, &'static str, &'static str)>, delay: Duration) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for (status, ctype, body) in responses {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 65536];
                let mut req = Vec::new();
                // Read headers and the declared body.
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                std::thread::sleep(delay);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        format!("http://{addr}/v1")
    }

    fn local(base: &str) -> AiConfig {
        AiConfig {
            provider: Provider::Local,
            model: "llama3.1".into(),
            base_url: Some(base.into()),
        }
    }

    fn ask(cfg: &AiConfig, timeout: Duration) -> Result<String, String> {
        let req = build_chat(cfg, "", &[ChatMsg::user("hi")], "ctx");
        send(&req, cfg, timeout)
    }

    #[test]
    fn client_maps_http_errors() {
        let ok = r#"{"choices":[{"message":{"content":"hello there"}}]}"#;
        let base = serve(
            vec![
                (200, "application/json", ok),
                (401, "application/json", r#"{"error":{"message":"bad"}}"#),
                (
                    404,
                    "application/json",
                    r#"{"error":{"message":"model not found"}}"#,
                ),
                (500, "text/html", "<html>oops</html>"),
                (200, "text/html", "<html>captive portal</html>"),
                (
                    418,
                    "application/json",
                    r#"{"error":{"message":"short and stout"}}"#,
                ),
            ],
            Duration::ZERO,
        );
        let cfg = local(&base);
        let t = Duration::from_secs(10);
        assert_eq!(ask(&cfg, t), Ok("hello there".into()));
        assert!(
            ask(&cfg, t)
                .unwrap_err()
                .contains("rejected the request (401)")
        );
        assert!(
            ask(&cfg, t)
                .unwrap_err()
                .contains("Model \"llama3.1\" wasn't found")
        );
        assert!(ask(&cfg, t).unwrap_err().contains("having issues"));
        assert!(
            ask(&cfg, t).unwrap_err().contains("could not read"),
            "HTML with 200"
        );
        assert!(ask(&cfg, t).unwrap_err().contains("(418): short and stout"));
        // Nothing listening.
        let dead = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let e = ask(&local(&format!("http://{dead}/v1")), t).unwrap_err();
        assert!(e.starts_with("Couldn't reach the local server"), "{e}");
    }

    #[test]
    fn client_timeout() {
        let base = serve(
            vec![(200, "application/json", "{}")],
            Duration::from_secs(3),
        );
        let started = std::time::Instant::now();
        let e = ask(&local(&base), Duration::from_millis(400)).unwrap_err();
        assert!(e.contains("did not answer within"), "{e}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn tls_failure_says_certificate() {
        // A plain-HTTP server answering a TLS client: the handshake fails.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                // Read the ClientHello first: closing with unread data sends a
                // reset on Windows, which the client would see before TLS.
                let mut hello = [0u8; 4096];
                let _ = s.read(&mut hello);
                let _ = s.write_all(b"HTTP/1.1 400 Bad\r\nContent-Length: 0\r\n\r\n");
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let cfg = AiConfig {
            provider: Provider::Local,
            model: "m".into(),
            base_url: Some(format!("https://{addr}/v1")),
        };
        let e = ask(&cfg, Duration::from_secs(5)).unwrap_err();
        assert!(e.contains("secure connection"), "{e}");
    }

    #[test]
    fn errors_never_show_the_key() {
        let cfg = AiConfig {
            provider: Provider::Gemini,
            model: "m".into(),
            base_url: None,
        };
        let mut req = build_chat(&cfg, "SECRET-KEY-123", &[ChatMsg::user("hi")], "");
        // Point it at a dead local port but keep the key in the query.
        let dead = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        req.url = format!("http://{dead}/x?key=SECRET-KEY-123");
        let e = send(&req, &cfg, Duration::from_secs(5)).unwrap_err();
        assert!(!e.contains("SECRET"), "{e}");
    }
}
