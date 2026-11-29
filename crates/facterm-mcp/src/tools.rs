//! Tool logic that needs more than one app round trip: waiting for output
//! and running a command.

use crate::bridge::{AppRequest, Bridge};
use crate::gate::Tool;
use std::time::Duration;

/// Longest any wait may take.
pub const MAX_WAIT: Duration = Duration::from_secs(300);
const POLL: Duration = Duration::from_millis(200);
/// Lines compared to find new output.
const WINDOW: usize = 2000;
/// How long `send` may wait for the user's approval (the app's own
/// timeout is at most an hour).
const SEND_WAIT: Duration = Duration::from_secs(65 * 60);
const SLOW: &str = "facterm did not answer in time (a dialog may be open in facterm).";

async fn within<T>(
    deadline: tokio::time::Instant,
    f: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout_at(deadline, f)
        .await
        .unwrap_or_else(|_| Err(SLOW.to_string()))
}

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
    diff(before, after).0
}

/// `new_since`, and whether the two windows overlapped (if not, output was
/// lost between them).
fn diff(before: &str, after: &str) -> (String, bool) {
    let b: Vec<&str> = before.lines().collect();
    let a: Vec<&str> = after.lines().collect();
    if b.is_empty() {
        return (after.to_string(), true);
    }
    let base = &b[..b.len() - 1];
    for s in 0..base.len() {
        let tail = &base[s..];
        if tail.len() <= a.len() && a[..tail.len()] == *tail {
            return (a[tail.len()..].join("\n"), true);
        }
    }
    // No common lines: nothing was lost unless the window is full.
    (a.join("\n"), a.len() < WINDOW)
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
    let start = within(deadline, b.output(pane, Some(WINDOW))).await?;
    let start_last = start.lines().last().unwrap_or_default().to_string();
    loop {
        tokio::time::sleep(POLL).await;
        let now = match tokio::time::timeout_at(deadline, b.output(pane, Some(WINDOW))).await {
            Ok(r) => r?,
            Err(_) => return Ok(None),
        };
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
    let start = tokio::time::Instant::now();
    let before = within(start + timeout.min(MAX_WAIT), b.output(pane, Some(WINDOW))).await?;
    let prompt_re = regex::Regex::new(r"[>#$%]\s*$").expect("valid");
    // The prompt we expect back: the line the command is typed on.
    let prompt = before
        .lines()
        .last()
        .map(str::trim)
        .filter(|l| prompt_re.is_match(l))
        .map(String::from);
    within(
        tokio::time::Instant::now() + SEND_WAIT,
        b.call(AppRequest::Send {
            pane,
            bytes: format!("{line}\r").into_bytes(),
            tool: Tool::RunCommand,
            text: line.to_string(),
        }),
    )
    .await?;
    // Approval may have taken a while: the timeout starts once it is sent.
    let deadline = tokio::time::Instant::now() + timeout.min(MAX_WAIT);
    let mut last = String::new();
    let mut stable = 0u32;
    loop {
        tokio::time::sleep(POLL).await;
        let now = match tokio::time::timeout_at(deadline, b.output(pane, Some(WINDOW))).await {
            Ok(r) => r?,
            Err(_) => {
                return Ok(CommandResult {
                    output: last,
                    completed: false,
                });
            }
        };
        let (fresh, overlapped) = diff(&before, &now);
        let fresh = if overlapped {
            fresh
        } else {
            format!("[output truncated: only the last {WINDOW} lines are available]\n{fresh}")
        };
        stable = if fresh == last { stable + 1 } else { 0 };
        let lines: Vec<&str> = fresh.lines().collect();
        let tail = lines.last().map(|l| l.trim()).unwrap_or("");
        // The same prompt as before (seen twice), or any prompt-looking line
        // that stays put for a second (the prompt changed, e.g. `conf t`).
        let done = lines.len() >= 2
            && match &prompt {
                Some(p) if tail == p => stable >= 1,
                _ => prompt_re.is_match(tail) && stable >= 5,
            };
        last = fresh;
        if done {
            return Ok(CommandResult {
                output: last,
                completed: true,
            });
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(CommandResult {
                output: last,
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

    /// A fake app whose command output arrives in timed chunks.
    fn staged(chunks: Vec<(u64, String)>) -> Bridge {
        let (bridge, mut rx) = channel(Arc::new(|| {}));
        let buf = Arc::new(Mutex::new("router#".to_string()));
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
                        let cmd = String::from_utf8_lossy(&bytes).trim_end().to_string();
                        buf.lock().unwrap().push_str(&format!("{cmd}\n"));
                        let buf = buf.clone();
                        let chunks = chunks.clone();
                        tokio::spawn(async move {
                            for (delay, text) in chunks {
                                tokio::time::sleep(Duration::from_millis(delay)).await;
                                buf.lock().unwrap().push_str(&text);
                            }
                        });
                        Ok(serde_json::json!({"sent": true}))
                    }
                    _ => Err("unsupported".into()),
                };
                let _ = reply.send(r);
            }
        });
        bridge
    }

    #[tokio::test]
    async fn run_command_waits_for_the_real_prompt() {
        let b = staged(vec![
            (
                100,
                "CPU utilization for five seconds: 1%; one minute: 2%\n".into(),
            ),
            (900, " PID Runtime(ms)\n   1  100\nrouter#".into()),
        ]);
        let r = run_command(&b, 1, "show processes cpu", Duration::from_secs(5))
            .await
            .unwrap();
        assert!(r.completed);
        assert!(r.output.ends_with("   1  100\nrouter#"), "{:?}", r.output);
    }

    #[tokio::test]
    async fn long_output_is_marked_truncated() {
        let mut big = String::new();
        for i in 0..3000 {
            big.push_str(&format!("config line {i}\n"));
        }
        big.push_str("router#");
        let b = staged(vec![(100, big)]);
        let r = run_command(&b, 1, "show running-config", Duration::from_secs(5))
            .await
            .unwrap();
        assert!(r.completed);
        assert!(
            r.output.starts_with("[output truncated"),
            "{}",
            &r.output[..80]
        );
        assert!(r.output.contains("config line 2999"));
    }

    #[tokio::test]
    async fn stalled_app_respects_the_timeout() {
        let (b, mut rx) = channel(Arc::new(|| {}));
        tokio::spawn(async move {
            while let Some((_req, reply)) = rx.recv().await {
                tokio::time::sleep(Duration::from_secs(3)).await; // UI frozen
                let _ = reply.send(Ok(serde_json::json!({"text": ""})));
            }
        });
        let t = tokio::time::Instant::now();
        let r = wait_for(&b, 1, "x", Duration::from_secs(1)).await;
        assert!(
            t.elapsed() < Duration::from_millis(1600),
            "{:?}",
            t.elapsed()
        );
        assert!(matches!(r, Ok(None) | Err(_)));
        let t = tokio::time::Instant::now();
        let _ = run_command(&b, 1, "ls", Duration::from_secs(1)).await;
        assert!(
            t.elapsed() < Duration::from_millis(1600),
            "{:?}",
            t.elapsed()
        );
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
