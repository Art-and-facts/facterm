//! Authentication helpers: the in-terminal prompt line editor, `~` expansion,
//! and connecting to the platform's SSH agent.

use russh::keys::agent::client::AgentClient;
use russh::keys::agent::client::AgentStream;
use std::path::{Path, PathBuf};

/// What one chunk of keyboard input did to a prompt.
#[derive(Debug, PartialEq, Eq)]
pub enum PromptStep {
    /// Still typing; `echo` is what to show (empty for hidden prompts).
    Pending {
        echo: Vec<u8>,
    },
    Done(String),
    /// Ctrl+C.
    Cancel,
}

/// Line editor for prompts typed into the terminal (baseline §2).
pub struct PromptLine {
    buf: Vec<u8>,
    echo: bool,
    /// Bytes after the submitting Enter (typed ahead).
    rest: Vec<u8>,
    /// Echo produced by the chunk that ended the line.
    last_echo: Vec<u8>,
}

impl PromptLine {
    pub fn new(echo: bool) -> PromptLine {
        PromptLine {
            buf: Vec::new(),
            echo,
            rest: Vec::new(),
            last_echo: Vec::new(),
        }
    }

    /// Input that followed the Enter which completed the line.
    pub fn take_rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.rest)
    }

    /// Echo for the characters typed in the same chunk as the final Enter.
    pub fn take_echo(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.last_echo)
    }

    pub fn feed(&mut self, bytes: &[u8]) -> PromptStep {
        let mut shown = Vec::new();
        for (i, &b) in bytes.iter().enumerate() {
            match b {
                b'\r' | b'\n' => {
                    let mut rest = &bytes[i + 1..];
                    // CR LF counts as one Enter.
                    if b == b'\r' && rest.first() == Some(&b'\n') {
                        rest = &rest[1..];
                    }
                    self.rest = rest.to_vec();
                    self.last_echo = shown;
                    return PromptStep::Done(String::from_utf8_lossy(&self.buf).into_owned());
                }
                0x03 => return PromptStep::Cancel,
                0x7f | 0x08 => {
                    // Drop one whole UTF-8 character.
                    while let Some(last) = self.buf.pop() {
                        if last & 0xC0 != 0x80 {
                            break;
                        }
                    }
                    if self.echo {
                        shown.extend_from_slice(b"\x08 \x08");
                    }
                }
                b if b >= 0x20 => {
                    self.buf.push(b);
                    if self.echo {
                        shown.push(b);
                    }
                }
                _ => {}
            }
        }
        PromptStep::Pending { echo: shown }
    }
}

/// `~` and `~/rest` become paths under `home`; anything else is unchanged.
pub fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        return home.to_path_buf();
    }
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

/// Where to find an SSH agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSource {
    /// The platform default: `SSH_AUTH_SOCK` on Unix; the OpenSSH agent
    /// pipe, then Pageant, on Windows.
    Platform,
    /// No agent (tests).
    None,
}

pub type DynAgent = AgentClient<Box<dyn AgentStream + Send + Unpin + 'static>>;

pub async fn connect_agent(source: &AgentSource) -> Result<DynAgent, String> {
    match source {
        AgentSource::None => Err("No SSH agent is available.".into()),
        AgentSource::Platform => platform_agent().await,
    }
}

#[cfg(unix)]
async fn platform_agent() -> Result<DynAgent, String> {
    let Some(sock) = std::env::var_os("SSH_AUTH_SOCK").filter(|s| !s.is_empty()) else {
        return Err("No SSH agent: SSH_AUTH_SOCK is not set.".into());
    };
    AgentClient::connect_uds(&sock)
        .await
        .map(|a| a.dynamic())
        .map_err(|e| format!("No SSH agent at {}: {e}", PathBuf::from(sock).display()))
}

#[cfg(windows)]
async fn platform_agent() -> Result<DynAgent, String> {
    const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
    if let Ok(a) = AgentClient::connect_named_pipe(OPENSSH_PIPE).await {
        return Ok(a.dynamic());
    }
    if let Ok(a) = AgentClient::connect_pageant().await {
        return Ok(a.dynamic());
    }
    Err(
        "No SSH agent: neither the OpenSSH Authentication Agent service nor Pageant is running."
            .into(),
    )
}

/// Prompts that ask for the account password (auto-answered with the stored one).
pub fn is_password_prompt(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    p.contains("password") || p.contains("passcode")
}

/// True for key files that need a passphrase (OpenSSH, legacy PEM, PuTTY).
pub fn key_is_encrypted(text: &str) -> bool {
    if let Ok(k) = russh::keys::PrivateKey::from_openssh(text) {
        return k.is_encrypted();
    }
    text.contains("ENCRYPTED")
        || text
            .lines()
            .any(|l| l.starts_with("Encryption:") && !l.trim_end().ends_with("none"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_line_edits_and_submits() {
        let mut p = PromptLine::new(false);
        assert_eq!(p.feed(b"pa"), PromptStep::Pending { echo: vec![] });
        assert_eq!(p.feed(b"x\x7f"), PromptStep::Pending { echo: vec![] });
        assert_eq!(p.feed(b"ss\x01\r"), PromptStep::Done("pass".into()));
    }

    #[test]
    fn prompt_line_echoes_when_asked() {
        let mut p = PromptLine::new(true);
        assert_eq!(
            p.feed(b"ab"),
            PromptStep::Pending {
                echo: b"ab".to_vec()
            }
        );
        assert_eq!(
            p.feed(b"\x7f"),
            PromptStep::Pending {
                echo: b"\x08 \x08".to_vec()
            }
        );
        assert_eq!(p.feed(b"\n"), PromptStep::Done("a".into()));
    }

    #[test]
    fn prompt_line_backspace_removes_whole_utf8_char() {
        let mut p = PromptLine::new(false);
        p.feed("é".as_bytes());
        p.feed(b"\x7f");
        assert_eq!(p.feed(b"\r"), PromptStep::Done(String::new()));
    }

    #[test]
    fn prompt_line_keeps_echo_and_rest_of_the_final_chunk() {
        let mut p = PromptLine::new(true);
        assert_eq!(p.feed(b"123\r\nnext\r"), PromptStep::Done("123".into()));
        assert_eq!(p.take_echo(), b"123");
        assert_eq!(p.take_rest(), b"next\r");
    }

    #[test]
    fn prompt_line_ctrl_c_cancels() {
        assert_eq!(PromptLine::new(false).feed(b"ab\x03"), PromptStep::Cancel);
    }

    #[test]
    fn tilde_expansion() {
        let home = Path::new("/home/u");
        assert_eq!(expand_tilde("~/.ssh/id", home), home.join(".ssh/id"));
        assert_eq!(expand_tilde("~", home), home.to_path_buf());
        assert_eq!(expand_tilde("/abs/id", home), PathBuf::from("/abs/id"));
        assert_eq!(expand_tilde("~other/id", home), PathBuf::from("~other/id"));
    }

    #[test]
    fn password_prompt_detection() {
        assert!(is_password_prompt("Password: "));
        assert!(is_password_prompt("Enter PASSCODE:"));
        assert!(!is_password_prompt("Token: "));
    }
}
