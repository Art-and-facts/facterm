//! The MCP server: rmcp tools over Streamable HTTP on 127.0.0.1, behind a
//! bearer token. Every tool goes through the app bridge, where the access
//! gate is applied.

use crate::bridge::{AppRequest, Bridge};
use crate::gate::Tool;
use crate::tools;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited, combinators::BoxBody};
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Largest request body accepted.
pub const MAX_BODY: usize = 1024 * 1024;

const INSTRUCTIONS: &str = "facterm is a terminal app for network engineers. Use list_workspaces and list_panes to find panes (only workspaces the user shared are visible), read_output to read a pane, and send_input or run_command to type into it. Depending on the workspace's access level, input may need the user's approval in facterm, or may be refused. Output may be redacted (IPs, secrets).";

#[derive(Deserialize, JsonSchema)]
pub struct ListPanesArgs {
    /// Only panes of this workspace.
    pub workspace_id: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadOutputArgs {
    pub pane_id: u64,
    /// The last N lines of scrollback and screen (max 5000). Omit for the visible screen.
    pub lines: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
pub struct WaitForArgs {
    pub pane_id: u64,
    /// A regular expression matched against each NEW line of output.
    pub pattern: String,
    /// Default 30, at most 300.
    pub timeout_secs: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SendInputArgs {
    pub pane_id: u64,
    /// Typed as is: include "\r" to press Enter.
    pub text: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct RunCommandArgs {
    pub pane_id: u64,
    /// One line; Enter is added.
    pub command: String,
    /// Wait for a prompt for up to this long. Default 30, at most 300.
    pub timeout_secs: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct OpenSessionArgs {
    pub workspace_id: u64,
    /// The name of a saved session.
    pub session_name: String,
}

fn secs(v: Option<u64>) -> Duration {
    Duration::from_secs(v.unwrap_or(30).clamp(1, 300))
}

fn pretty(v: serde_json::Value) -> String {
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

#[derive(Clone)]
#[allow(dead_code)] // `tool_router` is read by the generated handler
pub struct FactermMcp {
    bridge: Bridge,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl FactermMcp {
    pub fn new(bridge: Bridge) -> FactermMcp {
        FactermMcp {
            bridge,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(description = "List the workspaces shared with agents, with their access level.")]
    async fn list_workspaces(&self) -> Result<String, String> {
        self.bridge.call(AppRequest::Workspaces).await.map(pretty)
    }

    #[tool(
        description = "List terminal panes in shared workspaces: id, workspace, session name and type, connection state."
    )]
    async fn list_panes(&self, Parameters(a): Parameters<ListPanesArgs>) -> Result<String, String> {
        self.bridge
            .call(AppRequest::Panes {
                workspace: a.workspace_id,
            })
            .await
            .map(pretty)
    }

    #[tool(description = "Read a pane's visible screen, or the last N lines including scrollback.")]
    async fn read_output(
        &self,
        Parameters(a): Parameters<ReadOutputArgs>,
    ) -> Result<String, String> {
        self.bridge
            .output(a.pane_id, a.lines.map(|n| n.clamp(1, 5000)))
            .await
    }

    #[tool(
        description = "Wait until a new line of output in a pane matches a regular expression. Returns the line, or says it timed out."
    )]
    async fn wait_for(&self, Parameters(a): Parameters<WaitForArgs>) -> Result<String, String> {
        match tools::wait_for(&self.bridge, a.pane_id, &a.pattern, secs(a.timeout_secs)).await? {
            Some(line) => Ok(line),
            None => Ok("Timed out: no new line matched.".into()),
        }
    }

    #[tool(
        description = "Type text into a pane (include \\r for Enter). May need the user's approval."
    )]
    async fn send_input(&self, Parameters(a): Parameters<SendInputArgs>) -> Result<String, String> {
        let req = AppRequest::Send {
            pane: a.pane_id,
            bytes: a.text.clone().into_bytes(),
            tool: Tool::SendInput,
            text: a.text,
        };
        self.bridge.call(req).await.map(|_| "Sent.".to_string())
    }

    #[tool(
        description = "Run one command line in a pane (Enter is added) and return its output once a prompt comes back or the timeout passes. May need the user's approval."
    )]
    async fn run_command(
        &self,
        Parameters(a): Parameters<RunCommandArgs>,
    ) -> Result<String, String> {
        let r =
            tools::run_command(&self.bridge, a.pane_id, &a.command, secs(a.timeout_secs)).await?;
        Ok(if r.completed {
            r.output
        } else {
            format!("{}\n[timed out waiting for a prompt]", r.output)
        })
    }

    #[tool(
        description = "Open a saved session in a new tab of a shared workspace. Needs Full control or the user's approval."
    )]
    async fn open_session(
        &self,
        Parameters(a): Parameters<OpenSessionArgs>,
    ) -> Result<String, String> {
        self.bridge
            .call(AppRequest::Open {
                workspace: a.workspace_id,
                session: a.session_name,
            })
            .await
            .map(pretty)
    }

    #[tool(description = "Whether facterm's TFTP server is running, its address and folder.")]
    async fn tftp_status(&self) -> Result<String, String> {
        self.bridge.call(AppRequest::Tftp).await.map(pretty)
    }
}

#[tool_handler]
impl ServerHandler for FactermMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(INSTRUCTIONS)
    }
}

pub struct ServerHandle {
    pub addr: SocketAddr,
    stop: CancellationToken,
}

impl ServerHandle {
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    /// Stop listening and drop every agent connection.
    pub fn stop(&self) {
        self.stop.cancel();
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// Constant-time comparison.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn plain(status: u16, msg: &'static str) -> http::Response<BoxBody<Bytes, Infallible>> {
    http::Response::builder()
        .status(status)
        .header("content-type", "text/plain")
        .body(Full::new(Bytes::from_static(msg.as_bytes())).boxed())
        .expect("valid response")
}

/// Refuses a request after reading (and dropping) its body. Closing a
/// connection with unread input resets it on Windows, and the agent would see
/// a broken connection instead of the reason. The size and the time are
/// capped: whoever sends more, or stalls, is cut off.
async fn refuse(
    req: http::Request<hyper::body::Incoming>,
    status: u16,
    msg: &'static str,
) -> http::Response<BoxBody<Bytes, Infallible>> {
    let mut body = Limited::new(req.into_body(), MAX_BODY);
    let drained = async { while let Some(Ok(_)) = body.frame().await {} };
    let _ = tokio::time::timeout(Duration::from_secs(2), drained).await;
    plain(status, msg)
}

/// Start the server on `127.0.0.1:<port>` (0 = any free port).
pub async fn start(bridge: Bridge, token: String, port: u16) -> Result<ServerHandle, String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("The agent connector could not listen on 127.0.0.1:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let stop = CancellationToken::new();
    let config = StreamableHttpServerConfig::default()
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .with_cancellation_token(stop.child_token())
        .enforce_origin_validation();
    let mcp: StreamableHttpService<FactermMcp, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(FactermMcp::new(bridge.clone())),
        Default::default(),
        config,
    );
    let token = std::sync::Arc::new(format!("Bearer {token}"));
    let ct = stop.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = tokio::select! {
                _ = ct.cancelled() => break,
                r = listener.accept() => match r {
                    Ok(s) => s,
                    Err(_) => continue,
                },
            };
            let mcp = mcp.clone();
            let token = token.clone();
            let ct = ct.clone();
            tokio::spawn(async move {
                let svc =
                    hyper::service::service_fn(move |req: http::Request<hyper::body::Incoming>| {
                        let mut mcp = mcp.clone();
                        let token = token.clone();
                        async move {
                            let ok = req
                                .headers()
                                .get(http::header::AUTHORIZATION)
                                .is_some_and(|v| same(v.as_bytes(), token.as_bytes()));
                            if !ok {
                                return Ok::<_, Infallible>(
                                    refuse(req, 401, "missing or wrong bearer token").await,
                                );
                            }
                            let too_big = req
                                .headers()
                                .get(http::header::CONTENT_LENGTH)
                                .and_then(|v| v.to_str().ok()?.parse::<usize>().ok())
                                .is_some_and(|n| n > MAX_BODY);
                            if too_big {
                                return Ok(refuse(req, 413, "request too large").await);
                            }
                            let req = req.map(|b| Limited::new(b, MAX_BODY));
                            tower_service::Service::call(&mut mcp, req).await
                        }
                    });
                let conn = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc);
                tokio::pin!(conn);
                tokio::select! {
                    _ = conn.as_mut() => {}
                    _ = ct.cancelled() => conn.as_mut().graceful_shutdown(),
                }
            });
        }
    });
    Ok(ServerHandle { addr, stop })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Reply, channel};
    use std::sync::Arc;
    use tokio::sync::mpsc;

    fn fake_app(mut rx: mpsc::Receiver<(AppRequest, Reply)>) {
        tokio::spawn(async move {
            while let Some((req, reply)) = rx.recv().await {
                let r = match req {
                    AppRequest::Workspaces => {
                        Ok(serde_json::json!([{"id": 1, "name": "Lab", "access": "full"}]))
                    }
                    AppRequest::Output { .. } => Ok(serde_json::json!({"text": "router# "})),
                    AppRequest::Send { .. } => {
                        Err("This workspace is shared read-only: agents cannot send input.".into())
                    }
                    _ => Err("unsupported".into()),
                };
                let _ = reply.send(r);
            }
        });
    }

    async fn server() -> ServerHandle {
        let (bridge, rx) = channel(Arc::new(|| {}));
        fake_app(rx);
        start(bridge, "s3cret".into(), 0).await.unwrap()
    }

    fn post(
        url: &str,
        token: Option<&str>,
        origin: Option<&str>,
        session: Option<&str>,
        body: serde_json::Value,
    ) -> (u16, String, Option<String>) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut r = agent
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18");
        if let Some(t) = token {
            r = r.header("Authorization", &format!("Bearer {t}"));
        }
        if let Some(o) = origin {
            r = r.header("Origin", o);
        }
        if let Some(s) = session {
            r = r.header("Mcp-Session-Id", s);
        }
        let mut resp = r.send(body.to_string().as_bytes()).unwrap();
        let sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        (
            resp.status().as_u16(),
            resp.body_mut().read_to_string().unwrap_or_default(),
            sid,
        )
    }

    fn init() -> serde_json::Value {
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}})
    }

    async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        tokio::task::spawn_blocking(f).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rejects_missing_and_wrong_token() {
        let h = server().await;
        let url = h.url();
        let u = url.clone();
        assert_eq!(
            blocking(move || post(&u, None, None, None, init())).await.0,
            401
        );
        let u = url.clone();
        assert_eq!(
            blocking(move || post(&u, Some("nope"), None, None, init()))
                .await
                .0,
            401
        );
        assert_eq!(
            blocking(move || post(&url, Some("s3cret"), None, None, init()))
                .await
                .0,
            200
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_request_is_read_before_it_is_answered() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let h = server().await;
        let mut s = tokio::net::TcpStream::connect(h.addr).await.unwrap();
        let body = vec![b'x'; 256 * 1024];
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            h.addr,
            body.len()
        );
        s.write_all(head.as_bytes()).await.unwrap();
        // The body comes late: the answer must wait for it, or closing the
        // connection would reset it under the client's feet.
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.write_all(&body).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rejects_foreign_origin() {
        let h = server().await;
        let url = h.url();
        let (status, _, _) = blocking(move || {
            post(
                &url,
                Some("s3cret"),
                Some("https://evil.example"),
                None,
                init(),
            )
        })
        .await;
        assert_eq!(status, 403);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn initialize_list_and_call() {
        let h = server().await;
        let url = h.url();
        let (status, body, sid) = blocking({
            let u = url.clone();
            move || post(&u, Some("s3cret"), None, None, init())
        })
        .await;
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("facterm is a terminal app"), "{body}");
        let sid2 = sid.clone();
        let u = url.clone();
        blocking(move || {
            post(
                &u,
                Some("s3cret"),
                None,
                sid2.as_deref(),
                serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            )
        })
        .await;
        let call = |body: serde_json::Value| {
            let u = url.clone();
            let s = sid.clone();
            blocking(move || post(&u, Some("s3cret"), None, s.as_deref(), body))
        };
        let (_, tools, _) =
            call(serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await;
        for t in Tool::ALL {
            assert!(
                tools.contains(&format!("\"{}\"", t.name())),
                "{} missing: {tools}",
                t.name()
            );
        }
        let (_, ws, _) = call(serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_workspaces", "arguments": {}}})).await;
        assert!(ws.contains("Lab"), "{ws}");
        let (_, denied, _) = call(serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "send_input", "arguments": {"pane_id": 1, "text": "ls\r"}}})).await;
        assert!(
            denied.contains("\"isError\":true") && denied.contains("read-only"),
            "{denied}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stop_closes_port() {
        let h = server().await;
        let addr = h.addr;
        h.stop();
        drop(h);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err());
    }
}
