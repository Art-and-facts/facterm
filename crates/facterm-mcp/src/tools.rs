//! Tool logic that needs more than one app round trip: waiting for output
//! and running a command.

use crate::bridge::{AppRequest, Bridge};
use crate::gate::Tool;
use std::time::Duration;

/// Longest any wait may take.
pub const MAX_WAIT: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_millis(200);
/// Lines compared to find new output.
const WINDOW: usize = 400;

fn compile(pattern: &str) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| format!("Invalid pattern: {e}"))
}

/// The part of `after` that is new compared with `before`, both being
/// windows onto the end of the same buffer. The last line of `before` (the
/// prompt being typed on) is treated as changeable.
pub fn new_since(before: &str, after: &str) -> String {
    let b: Vec<&str> = before.lines().collect();
    let a: Vec<&str> = after.lines().collect();
    if b.is_empty() {
        return after.to_string();
    }
    let base = &b[..b.len() - 1];
    for s in 0..=base.len() {
        let tail = &base[s..];
        if tail.len() <= a.len() && a[..tail.len()] == *tail {
            return a[tail.len()..].join("\n");
        }
    }
    a.join("\n")
}

/// Wait until a line of NEW output matches `pattern`; `None` on timeout.
pub async fn wait_for(
    b: &Bridge,
    pane: u64,
    pattern: &str,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let re = compile(pattern)?;
    let deadline = tokio::time::Instant::now() + timeout.min(MAX_WAIT);
    let start = b.output(pane, Some(WINDOW)).await?;
    let start_last = start.lines().last().unwrap_or_default().to_string();
    loop {
        tokio::time::sleep(POLL).await;
        let now = b.output(pane, Some(WINDOW)).await?;
        let fresh = new_since(&start, &now);
        let mut lines = fresh.lines().peekable();
        if lines.peek() == Some(&start_last.as_str()) {
            lines.next(); // the unchanged prompt line
        }
        if let Some(hit) = lines.find(|l| re.is_match(l)) {
            return Ok(Some(hit.to_string()));
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(None);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    /// From the command line itself to the last line seen.
    pub output: String,
    /// A prompt came back before the timeout.
    pub completed: bool,
}

/// Type `line` + Enter (through the gate), then collect output until a
/// prompt-looking line or the timeout.
pub async fn run_command(
    b: &Bridge,
    pane: u64,
    line: &str,
    timeout: Duration,
) -> Result<CommandResult, String> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.contains(['\r', '\n']) {
        return Err("run_command takes one line; use send_input for several.".into());
    }
    let before = b.output(pane, Some(WINDOW)).await?;
    b.call(AppRequest::Send {
        pane,
        bytes: format!("{line}\r").into_bytes(),
        tool: Tool::RunCommand,
        text: line.to_string(),
    })
    .await?;
    // Approval may have taken a while: the timeout starts once it is sent.
    let deadline = tokio::time::Instant::now() + timeout.min(MAX_WAIT);
    let prompt = regex::Regex::new(r"[>#$%]\s*$").expect("valid");
    loop {
        tokio::time::sleep(POLL).await;
        let now = b.output(pane, Some(WINDOW)).await?;
        let fresh = new_since(&before, &now);
        let lines: Vec<&str> = fresh.lines().collect();
        if lines.len() >= 2 && lines.last().is_some_and(|l| prompt.is_match(l)) {
            return Ok(CommandResult {
                output: fresh,
                completed: true,
            });
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(CommandResult {
                output: fresh,
                completed: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Reply, channel};
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    /// A fake app: one pane whose output grows when input arrives.
    fn fake_app(
        mut rx: mpsc::Receiver<(AppRequest, Reply)>,
        buf: Arc<Mutex<String>>,
        respond: fn(&str) -> String,
    ) {
        tokio::spawn(async move {
            while let Some((req, reply)) = rx.recv().await {
                let r = match req {
                    AppRequest::Output { lines, .. } => {
                        let b = buf.lock().unwrap().clone();
                        let v: Vec<&str> = b.lines().collect();
                        let n = lines.unwrap_or(24).min(v.len());
                        Ok(serde_json::json!({"text": v[v.len() - n..].join("\n")}))
                    }
                    AppRequest::Send { bytes, .. } => {
                        let s = String::from_utf8_lossy(&bytes).to_string();
                        let buf = buf.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            let mut b = buf.lock().unwrap();
                            // Echo the command onto the prompt line, then the output.
                            b.push_str(s.trim_end_matches('\r'));
                            b.push('\n');
                            b.push_str(&respond(s.trim_end()));
                        });
                        Ok(serde_json::json!({"sent": true}))
                    }
                    _ => Err("unsupported".into()),
                };
                let _ = reply.send(r);
            }
        });
    }

    fn setup(respond: fn(&str) -> String) -> (Bridge, Arc<Mutex<String>>) {
        let (bridge, rx) = channel(Arc::new(|| {}));
        let buf = Arc::new(Mutex::new("old line\nrouter# ".to_string()));
        fake_app(rx, buf.clone(), respond);
        (bridge, buf)
    }

    #[tokio::test]
    async fn wait_for_matches_and_times_out() {
        let (b, buf) = setup(|_| String::new());
        // Old output does not count: only what arrives after the call.
        let r = wait_for(&b, 1, "old line", Duration::from_millis(500))
            .await
            .unwrap();
        assert_eq!(r, None);
        let b2 = b.clone();
        let waiter =
            tokio::spawn(
                async move { wait_for(&b2, 1, r"%LINK-\d", Duration::from_secs(5)).await },
            );
        tokio::time::sleep(Duration::from_millis(300)).await;
        buf.lock()
            .unwrap()
            .push_str("\n%LINK-3-UPDOWN: Interface Gi0/1, changed state to up\nrouter# ");
        let hit = waiter.await.unwrap().unwrap();
        assert_eq!(
            hit.as_deref(),
            Some("%LINK-3-UPDOWN: Interface Gi0/1, changed state to up")
        );
    }

    #[tokio::test]
    async fn run_command_returns_new_output() {
        let (b, _) = setup(|cmd| format!("output of {cmd}\nline 2\nrouter# "));
        let r = run_command(&b, 1, "show clock", Duration::from_secs(5))
            .await
            .unwrap();
        assert!(r.completed, "prompt seen");
        assert_eq!(
            r.output,
            "router# show clock\noutput of show clock\nline 2\nrouter# "
        );
        // A command that never returns a prompt times out with what it has.
        let (b, _) = setup(|_| "still going...".into());
        let r = run_command(&b, 1, "ping -t x", Duration::from_millis(900))
            .await
            .unwrap();
        assert!(!r.completed);
        assert!(r.output.contains("still going"));
    }

    #[tokio::test]
    async fn bad_regex_is_error() {
        let (b, _) = setup(|_| String::new());
        assert!(
            wait_for(&b, 1, "(unclosed", Duration::from_secs(1))
                .await
                .unwrap_err()
                .contains("pattern")
        );
    }

    #[tokio::test]
    async fn closed_app_is_error() {
        let (b, rx) = channel(Arc::new(|| {}));
        drop(rx);
        assert_eq!(
            b.output(1, None).await.unwrap_err(),
            crate::bridge::APP_GONE
        );
    }

    #[test]
    fn new_output_after_shifted_window() {
        assert_eq!(
            new_since("a\nb\n$ ", "a\nb\n$ ls\nfile\n$ "),
            "$ ls\nfile\n$ "
        );
        assert_eq!(
            new_since("a\nb\nc\n$ ", "c\n$ x\ny\n$ "),
            "$ x\ny\n$ ",
            "window scrolled"
        );
        assert_eq!(new_since("same\n$ ", "same\n$ "), "$ ");
        assert_eq!(new_since("", "hello"), "hello");
    }
}
