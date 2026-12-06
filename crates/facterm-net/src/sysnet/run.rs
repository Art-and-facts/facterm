//! Running system commands: explicit argv (never a shell), time-limited,
//! killed when the future is dropped.

use crate::util::with_timeout;
use crate::{NetError, Result};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

/// Captured output of a finished command.
#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

fn command(program: &str, args: &[&str]) -> Command {
    let mut c = Command::new(program);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        // Ask for untranslated output where the tool honours it.
        .env("LC_ALL", "C")
        .env("LANG", "C");
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console flashing from the GUI app.
        c.creation_flags(0x0800_0000);
    }
    c
}

fn spawn_err(program: &str, e: std::io::Error) -> NetError {
    if e.kind() == std::io::ErrorKind::NotFound {
        NetError::Command(format!("`{program}` is not installed or not in PATH"))
    } else {
        NetError::Command(format!("cannot run `{program}`: {e}"))
    }
}

/// Run and capture stdout/stderr.
pub async fn capture(program: &str, args: &[&str], limit: Duration) -> Result<CmdOutput> {
    let child = command(program, args)
        .spawn()
        .map_err(|e| spawn_err(program, e))?;
    with_timeout(limit, &format!("`{program}`"), async move {
        let out = child.wait_with_output().await?;
        Ok(CmdOutput {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    })
    .await
}

/// Run, forwarding each stdout line to `tx` as it arrives, and capture
/// everything. A closed receiver does not stop the command.
pub async fn stream(
    program: &str,
    args: &[&str],
    limit: Duration,
    tx: Option<mpsc::Sender<String>>,
) -> Result<CmdOutput> {
    let mut child = command(program, args)
        .spawn()
        .map_err(|e| spawn_err(program, e))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| NetError::Command("no stdout".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| NetError::Command("no stderr".into()))?;
    with_timeout(limit, &format!("`{program}`"), async move {
        let err_task = async {
            let mut v = Vec::new();
            let _ = stderr.read_to_end(&mut v).await;
            String::from_utf8_lossy(&v).into_owned()
        };
        let out_task = async {
            let mut lines = BufReader::new(stdout).split(b'\n');
            let mut all = String::new();
            while let Ok(Some(raw)) = lines.next_segment().await {
                let l = String::from_utf8_lossy(&raw)
                    .trim_end_matches('\r')
                    .to_string();
                if let Some(tx) = &tx {
                    let _ = tx.send(l.clone()).await;
                }
                all.push_str(&l);
                all.push('\n');
            }
            all
        };
        let (stdout, stderr) = tokio::join!(out_task, err_task);
        let status = child.wait().await?;
        if let Some(tx) = &tx {
            for l in stderr.lines().filter(|l| !l.trim().is_empty()) {
                let _ = tx.send(l.to_string()).await;
            }
        }
        Ok(CmdOutput {
            code: status.code(),
            stdout,
            stderr,
        })
    })
    .await
}
