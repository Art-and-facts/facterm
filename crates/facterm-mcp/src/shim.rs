//! `facterm mcp`: an MCP stdio server that forwards every message to the
//! running app's Streamable HTTP endpoint.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const NOT_RUNNING: &str = "facterm is not running, or its agent connector is off. Start facterm and turn on Settings → Agent connector.";
pub const DROPPED: &str = "facterm closed the connection before answering (agents were disconnected, or facterm quit). Nothing more was done.";
pub const BAD_TOKEN: &str = "facterm refused the agent token. Copy the current setup from facterm's Settings → Agent connector.";

/// Where the running app listens; written by the app, read by the shim.
#[derive(Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("url", &self.url)
            .field("token", &"••••")
            .finish()
    }
}

impl Endpoint {
    pub const FILE: &'static str = "agent-endpoint.json";

    pub fn load(dir: &Path) -> Result<Endpoint, String> {
        let text =
            std::fs::read_to_string(dir.join(Self::FILE)).map_err(|_| NOT_RUNNING.to_string())?;
        serde_json::from_str(&text).map_err(|_| NOT_RUNNING.to_string())
    }

    /// Written readable by the user only (it holds the token).
    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(Self::FILE);
        let tmp = dir.join(format!("{}.tmp", Self::FILE));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(serde_json::to_string(self).unwrap_or_default().as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(tmp, path)
    }

    pub fn remove(dir: &Path) {
        let _ = std::fs::remove_file(dir.join(Self::FILE));
    }
}

fn error(id: &Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

struct Shared<W> {
    out: Mutex<W>,
    session: Mutex<Option<String>>,
}

impl<W: Write> Shared<W> {
    fn emit(&self, v: &Value) {
        let mut o = self.out.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    }
}

/// Forward one message; write the answers (if any).
fn forward<W: Write>(agent: &ureq::Agent, ep: &Endpoint, sh: &Shared<W>, msg: &Value) {
    let id = msg
        .get("id")
        .filter(|_| msg.get("method").is_some())
        .cloned();
    let fail = |text: &str| {
        if let Some(id) = &id {
            sh.emit(&error(id, -32000, text));
        }
    };
    let mut r = agent
        .post(&ep.url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Authorization", &format!("Bearer {}", ep.token));
    if let Some(s) = sh.session.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        r = r.header("Mcp-Session-Id", &s);
    }
    let mut resp = match r.send(msg.to_string().as_bytes()) {
        Ok(r) => r,
        Err(_) => return fail(NOT_RUNNING),
    };
    if let Some(s) = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
    {
        *sh.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.to_string());
    }
    let status = resp.status().as_u16();
    let sse = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.starts_with("text/event-stream"));
    let body = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .unwrap_or_default();
    match status {
        401 => return fail(BAD_TOKEN),
        403 => return fail("facterm refused the connection."),
        404 => {
            // The app restarted: its session is gone.
            *sh.session.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return fail(
                "facterm was restarted. Reconnect the agent (restart its MCP connection).",
            );
        }
        202 | 204 => return,
        200..=299 => {}
        _ => return fail(&format!("facterm answered with an error ({status}).")),
    }
    let mut payloads = Vec::new();
    if sse {
        for line in body.lines() {
            if let Some(d) = line.strip_prefix("data:") {
                payloads.push(d.trim().to_string());
            }
        }
    } else {
        payloads.push(body);
    }
    let mut answered = false;
    let mut out = |v: &Value| {
        answered |= id.as_ref().is_some_and(|id| v.get("id") == Some(id));
        sh.emit(v);
    };
    for p in payloads {
        match serde_json::from_str::<Value>(&p) {
            Ok(Value::Array(items)) => items.iter().for_each(&mut out),
            Ok(v) if v.is_object() => out(&v),
            _ => {}
        }
    }
    // A request must always get an answer, or the agent waits forever.
    if !answered {
        fail(DROPPED);
    }
}

/// Run the shim until stdin closes. Returns the process exit code.
pub fn run<R: BufRead, W: Write + Send>(
    stdin: R,
    stdout: W,
    endpoint: Result<Endpoint, String>,
) -> i32 {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(std::time::Duration::from_secs(5)))
        .user_agent("facterm-mcp-shim")
        .build()
        .into();
    let sh = Arc::new(Shared {
        out: Mutex::new(stdout),
        session: Mutex::new(None),
    });
    std::thread::scope(|scope| {
        for line in stdin.lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => {
                    sh.emit(&error(&Value::Null, -32700, "Parse error"));
                    continue;
                }
            };
            let ep = match &endpoint {
                Ok(ep) => ep.clone(),
                Err(e) => {
                    if let Some(id) = msg.get("id").filter(|_| msg.get("method").is_some()) {
                        sh.emit(&error(id, -32000, e));
                    }
                    continue;
                }
            };
            // initialize and notifications go in order; other requests may
            // run long (wait_for, approvals), so they run side by side.
            let ordered = msg.get("id").is_none() || msg["method"] == "initialize";
            if ordered {
                forward(&agent, &ep, &sh, &msg);
            } else {
                let (agent, sh) = (agent.clone(), sh.clone());
                scope.spawn(move || forward(&agent, &ep, &sh, &msg));
            }
        }
    });
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{AppRequest, Reply, channel};
    use tokio::sync::mpsc;

    fn fake_app(mut rx: mpsc::Receiver<(AppRequest, Reply)>) {
        tokio::spawn(async move {
            while let Some((req, reply)) = rx.recv().await {
                let r = match req {
                    AppRequest::Workspaces => {
                        Ok(json!([{"id": 1, "name": "Lab", "access": "full"}]))
                    }
                    _ => Err("unsupported".into()),
                };
                let _ = reply.send(r);
            }
        });
    }

    fn lines(msgs: &[Value]) -> String {
        msgs.iter().map(|m| format!("{m}\n")).collect()
    }

    fn session() -> Vec<Value> {
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_workspaces", "arguments": {}}}),
        ]
    }

    async fn run_shim(input: String, ep: Result<Endpoint, String>) -> Vec<Value> {
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            assert_eq!(run(std::io::Cursor::new(input), &mut out, ep), 0);
            String::from_utf8(out)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        })
        .await
        .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shim_end_to_end() {
        let (bridge, rx) = channel(Arc::new(|| {}));
        fake_app(rx);
        let h = crate::server::start(bridge, "tok".into(), 0).await.unwrap();
        let out = run_shim(
            lines(&session()),
            Ok(Endpoint {
                url: h.url(),
                token: "tok".into(),
            }),
        )
        .await;
        assert_eq!(
            out.len(),
            2,
            "two answers, none for the notification: {out:?}"
        );
        let by_id = |id: i64| out.iter().find(|m| m["id"] == id).cloned().unwrap();
        assert!(by_id(1)["result"]["serverInfo"].is_object());
        assert!(
            by_id(2)["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Lab")
        );
        // Garbage in: a parse error, and the shim keeps going.
        let out = run_shim(
            "not json\n".into(),
            Ok(Endpoint {
                url: h.url(),
                token: "tok".into(),
            }),
        )
        .await;
        assert_eq!(out[0]["error"]["code"], -32700);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shim_reports_app_not_running() {
        let out = run_shim(lines(&session()), Err(NOT_RUNNING.into())).await;
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|m| m["error"]["message"] == NOT_RUNNING));
        // A stale endpoint file: nothing listens there any more.
        let dead = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let out = run_shim(
            lines(&session()[..1]),
            Ok(Endpoint {
                url: format!("http://{dead}/mcp"),
                token: "t".into(),
            }),
        )
        .await;
        assert_eq!(out[0]["error"]["message"], NOT_RUNNING);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shim_reports_bad_token() {
        let (bridge, rx) = channel(Arc::new(|| {}));
        fake_app(rx);
        let h = crate::server::start(bridge, "right".into(), 0)
            .await
            .unwrap();
        let out = run_shim(
            lines(&session()[..1]),
            Ok(Endpoint {
                url: h.url(),
                token: "wrong".into(),
            }),
        )
        .await;
        assert_eq!(out[0]["error"]["message"], BAD_TOKEN);
    }

    #[test]
    fn endpoint_debug_hides_the_token() {
        let ep = Endpoint {
            url: "u".into(),
            token: "SECRET-TOKEN".into(),
        };
        assert!(!format!("{ep:?}").contains("SECRET"));
    }

    #[test]
    fn endpoint_file_roundtrip_and_private() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Endpoint::load(dir.path()).unwrap_err(), NOT_RUNNING);
        let ep = Endpoint {
            url: "http://127.0.0.1:1/mcp".into(),
            token: "t".into(),
        };
        ep.write(dir.path()).unwrap();
        assert_eq!(Endpoint::load(dir.path()).unwrap().token, "t");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(Endpoint::FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "only the user can read the token");
        }
        Endpoint::remove(dir.path());
        assert!(Endpoint::load(dir.path()).is_err());
    }
}
