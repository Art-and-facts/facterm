//! Shim → Streamable HTTP server → a fake app that applies the gate, for
//! each access level, plus the kill switch.

use facterm_core::workspace::AgentAccess;
use facterm_mcp::bridge::{AppRequest, Reply, channel};
use facterm_mcp::gate::{Decision, decide};
use facterm_mcp::shim::{Endpoint, run};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct App {
    level: Option<AgentAccess>,
    sent: Vec<Vec<u8>>,
    waiting: Vec<(Reply, Vec<u8>)>,
}

/// One workspace (id 1) with one pane (id 7).
fn fake_app(state: Arc<Mutex<App>>, mut rx: tokio::sync::mpsc::Receiver<(AppRequest, Reply)>) {
    tokio::spawn(async move {
        while let Some((req, reply)) = rx.recv().await {
            let mut st = state.lock().unwrap();
            let level = st.level.unwrap_or(AgentAccess::Off);
            match req {
                AppRequest::Workspaces => {
                    let v = if level == AgentAccess::Off {
                        json!([])
                    } else {
                        json!([{"id": 1}])
                    };
                    let _ = reply.send(Ok(v));
                }
                AppRequest::Output { .. } => {
                    let _ = reply.send(match decide(level, facterm_mcp::gate::Tool::ReadOutput) {
                        Decision::Deny(m) => Err(m),
                        _ => Ok(json!({"text": "router#"})),
                    });
                }
                AppRequest::Send { bytes, tool, .. } => match decide(level, tool) {
                    Decision::Deny(m) => {
                        let _ = reply.send(Err(m));
                    }
                    Decision::Ask => st.waiting.push((reply, bytes)),
                    Decision::Allow => {
                        st.sent.push(bytes);
                        let _ = reply.send(Ok(json!({"sent": true})));
                    }
                },
                _ => {
                    let _ = reply.send(Err("unsupported".into()));
                }
            }
        }
    });
}

fn msgs(calls: &[Value]) -> String {
    let mut v = vec![
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ];
    for (i, c) in calls.iter().enumerate() {
        v.push(json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": c}));
    }
    v.iter().map(|m| format!("{m}\n")).collect()
}

fn tool(name: &str, args: Value) -> Value {
    json!({"name": name, "arguments": args})
}

/// Run the shim in a thread; returns the answers by id.
fn shim(ep: Endpoint, input: String) -> std::thread::JoinHandle<Vec<Value>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        run(std::io::Cursor::new(input), &mut out, Ok(ep));
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    })
}

fn answer(out: &[Value], id: u64) -> &Value {
    out.iter()
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("no answer {id}: {out:?}"))
}

fn is_error(v: &Value) -> bool {
    v["result"]["isError"] == true || v.get("error").is_some()
}

fn send_ls() -> Value {
    tool("send_input", json!({"pane_id": 7, "text": "show ver\r"}))
}

async fn setup(
    level: AgentAccess,
) -> (Arc<Mutex<App>>, facterm_mcp::server::ServerHandle, Endpoint) {
    let state = Arc::new(Mutex::new(App {
        level: Some(level),
        ..App::default()
    }));
    let (bridge, rx) = channel(Arc::new(|| {}));
    fake_app(state.clone(), rx);
    let h = facterm_mcp::server::start(bridge, "tok".into(), 0)
        .await
        .unwrap();
    let ep = Endpoint {
        url: h.url(),
        token: "tok".into(),
    };
    (state, h, ep)
}

#[tokio::test(flavor = "multi_thread")]
async fn e2e_each_level() {
    // Off: invisible, nothing readable or writable.
    let (st, _h, ep) = setup(AgentAccess::Off).await;
    let out = tokio::task::spawn_blocking(move || {
        shim(
            ep,
            msgs(&[
                tool("list_workspaces", json!({})),
                tool("read_output", json!({"pane_id": 7})),
                send_ls(),
            ]),
        )
        .join()
        .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(answer(&out, 1)["result"]["content"][0]["text"], "[]");
    assert!(is_error(answer(&out, 2)) && is_error(answer(&out, 3)));
    assert!(st.lock().unwrap().sent.is_empty());

    // Read-only: reads work, input refused.
    let (st, _h, ep) = setup(AgentAccess::ReadOnly).await;
    let out = tokio::task::spawn_blocking(move || {
        shim(
            ep,
            msgs(&[tool("read_output", json!({"pane_id": 7})), send_ls()]),
        )
        .join()
        .unwrap()
    })
    .await
    .unwrap();
    assert!(!is_error(answer(&out, 1)));
    assert!(is_error(answer(&out, 2)));
    assert!(st.lock().unwrap().sent.is_empty());

    // Approve: waits; Allow sends exactly the text; Deny sends nothing.
    let (st, _h, ep) = setup(AgentAccess::Approve).await;
    let ep2 = ep.clone();
    let t = shim(ep, msgs(&[send_ls()]));
    while st.lock().unwrap().waiting.is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(st.lock().unwrap().sent.is_empty(), "nothing before Allow");
    {
        let mut s = st.lock().unwrap();
        let (reply, bytes) = s.waiting.pop().unwrap();
        s.sent.push(bytes);
        let _ = reply.send(Ok(json!({"sent": true})));
    }
    let out = tokio::task::spawn_blocking(move || t.join().unwrap())
        .await
        .unwrap();
    assert!(!is_error(answer(&out, 1)));
    assert_eq!(st.lock().unwrap().sent, vec![b"show ver\r".to_vec()]);
    let t = shim(ep2, msgs(&[send_ls()]));
    while st.lock().unwrap().waiting.is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    {
        let (reply, _) = st.lock().unwrap().waiting.pop().unwrap();
        let _ = reply.send(Err(
            "The user denied this request in facterm. Nothing was sent.".into(),
        ));
    }
    let out = tokio::task::spawn_blocking(move || t.join().unwrap())
        .await
        .unwrap();
    assert!(is_error(answer(&out, 1)));
    assert_eq!(st.lock().unwrap().sent.len(), 1);

    // Full: sent at once.
    let (st, _h, ep) = setup(AgentAccess::Full).await;
    let out = tokio::task::spawn_blocking(move || shim(ep, msgs(&[send_ls()])).join().unwrap())
        .await
        .unwrap();
    assert!(!is_error(answer(&out, 1)));
    assert_eq!(st.lock().unwrap().sent.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn e2e_kill_switch() {
    let (st, h, ep) = setup(AgentAccess::Approve).await;
    let t = shim(ep.clone(), msgs(&[send_ls()]));
    while st.lock().unwrap().waiting.is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Kill: waiting requests are denied and the server stops.
    st.lock().unwrap().waiting.clear();
    h.stop();
    drop(h);
    let out = tokio::task::spawn_blocking(move || t.join().unwrap())
        .await
        .unwrap();
    assert!(is_error(answer(&out, 1)), "{out:?}");
    assert!(st.lock().unwrap().sent.is_empty());
    // Afterwards the shim reports that facterm is not reachable.
    let out = tokio::task::spawn_blocking(move || shim(ep, msgs(&[])).join().unwrap())
        .await
        .unwrap();
    assert_eq!(
        answer(&out, 0)["error"]["message"],
        facterm_mcp::shim::NOT_RUNNING
    );
}
