//! AI panel and device analysis: state and the pure helpers behind them.

use facterm_core::ai::{AiConfig, ChatMsg, Provider};
use facterm_core::parsers::DeviceAnalysis;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Lines of terminal output sent as context (§10.2).
pub const CONTEXT_LINES: usize = 400;
pub const CONTEXT_CHARS: usize = 60_000;

/// The redacted tail of a buffer, and how many lines it holds.
pub fn context_for(buffer: &str) -> (String, usize) {
    let tail = facterm_core::redact::tail_lines(buffer, CONTEXT_LINES, CONTEXT_CHARS);
    let text = facterm_core::redact::redact(&tail);
    let n = if text.is_empty() {
        0
    } else {
        text.lines().count()
    };
    (text, n)
}

/// Bytes that put `text` on the command line without running it (§10.4):
/// one trailing newline is dropped; a single line is typed as is; several
/// lines need bracketed paste, else `None` (they would run).
pub fn insert_bytes(text: &str, bracketed: bool) -> Option<Vec<u8>> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    let clean: String = text.chars().filter(|&c| c != '\x1b').collect();
    if !clean.contains(['\n', '\r']) {
        return Some(clean.into_bytes());
    }
    if !bracketed {
        return None;
    }
    let mode = facterm_term::keys::TermModeFlags {
        bracketed_paste: true,
        ..Default::default()
    };
    Some(facterm_term::keys::encode_paste(&clean, mode))
}

/// Bytes that run `text`: each line followed by Enter.
pub fn run_bytes(text: &str) -> Vec<u8> {
    let text = text.trim_end_matches(['\n', '\r']);
    let mut out: Vec<u8> = text
        .replace("\r\n", "\n")
        .replace('\n', "\r")
        .chars()
        .filter(|&c| c != '\x1b')
        .collect::<String>()
        .into_bytes();
    out.push(b'\r');
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seg {
    Text(String),
    Code { lang: String, body: String },
}

/// Split a reply into prose and fenced code blocks.
pub fn segments(reply: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut code: Option<(String, String)> = None;
    for line in reply.split_inclusive('\n') {
        let trimmed = line.trim_start();
        match &mut code {
            None if trimmed.starts_with("```") => {
                if !text.trim().is_empty() {
                    out.push(Seg::Text(text.trim_end().to_string()));
                }
                text.clear();
                code = Some((
                    trimmed.trim_start_matches('`').trim().to_string(),
                    String::new(),
                ));
            }
            None => text.push_str(line),
            Some((lang, body)) => {
                if trimmed.starts_with("```") {
                    out.push(Seg::Code {
                        lang: std::mem::take(lang),
                        body: std::mem::take(body),
                    });
                    code = None;
                } else {
                    body.push_str(line);
                }
            }
        }
    }
    if let Some((lang, body)) = code {
        out.push(Seg::Code { lang, body });
    }
    if !text.trim().is_empty() {
        out.push(Seg::Text(text.trim_end().to_string()));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    /// Shown, never sent back to the model.
    Error,
}

#[derive(Debug, Clone)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

/// The history to send: errors are left out.
pub fn history(msgs: &[Message]) -> Vec<ChatMsg> {
    msgs.iter()
        .filter_map(|m| match m.role {
            Role::User => Some(ChatMsg::user(&m.text)),
            Role::Assistant => Some(ChatMsg::assistant(&m.text)),
            Role::Error => None,
        })
        .collect()
}

/// A request running on a worker thread.
pub struct Pending<T>(pub Receiver<Result<T, String>>);

impl<T> Pending<T> {
    /// `Some` once the worker answered (or died).
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.0.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err("The request stopped unexpectedly.".into()))
            }
        }
    }
}

/// Run `f` on the runtime's blocking pool; repaint when it is done.
pub fn spawn<T: Send + 'static>(
    rt: &tokio::runtime::Handle,
    ctx: &egui::Context,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Pending<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    rt.spawn_blocking(move || {
        let _ = tx.send(f());
        ctx.request_repaint();
    });
    Pending(rx)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisKind {
    Quick,
    Ai,
}

pub struct Analysis {
    pub kind: AnalysisKind,
    pub pending: Option<Pending<DeviceAnalysis>>,
    pub result: Option<Result<DeviceAnalysis, String>>,
}

/// The AI settings form. `Debug` never shows the key.
#[derive(Clone)]
pub struct SettingsForm {
    pub provider: Provider,
    pub model: String,
    pub base_url: String,
    pub key: String,
    /// A key is already stored for `provider`.
    pub has_key: bool,
}

impl std::fmt::Debug for SettingsForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsForm")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .field(
                "key",
                &if self.key.is_empty() {
                    ""
                } else {
                    "••••"
                },
            )
            .field("has_key", &self.has_key)
            .finish()
    }
}

impl SettingsForm {
    pub fn can_save(&self) -> bool {
        if self.provider == Provider::Local {
            !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
        } else {
            !self.key.trim().is_empty() || self.has_key
        }
    }

    pub fn config(&self) -> AiConfig {
        AiConfig {
            provider: self.provider,
            model: self.model.trim().to_string(),
            base_url: (self.provider == Provider::Local).then(|| self.base_url.trim().to_string()),
        }
    }
}

#[derive(Default)]
pub struct AiUi {
    pub open: bool,
    pub messages: Vec<Message>,
    pub input: String,
    pub include_output: bool,
    pub pending: Option<Pending<String>>,
    /// Lines of context the last request carried.
    pub last_context_lines: Option<usize>,
    pub settings: Option<SettingsForm>,
    pub analysis: Option<Analysis>,
    /// A Run waiting for the user's confirmation: (pane, text).
    pub confirm_run: Option<(facterm_core::layout::PaneId, String)>,
}

impl AiUi {
    pub fn new() -> AiUi {
        AiUi {
            include_output: true,
            ..AiUi::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_is_tail_and_redacted() {
        let mut buf = String::new();
        for i in 0..500 {
            buf.push_str(&format!("line {i}\n"));
        }
        buf.push_str("Router(config)#enable secret 5 $1$abcd$Q2wE3rT4yU5iO6pP7aS8d.\n");
        buf.push_str("interface Gi0/1 ip address 192.0.2.10 255.255.255.0\n");
        let (ctx, n) = context_for(&buf);
        assert_eq!(n, CONTEXT_LINES);
        assert!(
            !ctx.contains("line 101\n") && ctx.contains("line 102\n"),
            "the last 400 lines"
        );
        assert!(!ctx.contains("Q2wE3rT4"), "secret hash redacted: {ctx}");
        assert!(!ctx.contains("192.0.2.10"), "public IP redacted");
        assert!(ctx.contains("255.255.255.0"), "netmask kept");
        let huge = "x".repeat(200_000);
        assert!(context_for(&huge).0.chars().count() <= CONTEXT_CHARS);
    }

    #[test]
    fn insert_is_bracketed_without_enter() {
        assert_eq!(
            insert_bytes("show version\n", false).unwrap(),
            b"show version",
            "no Enter"
        );
        assert_eq!(
            insert_bytes("ls\x1b[2J", false).unwrap(),
            b"ls[2J",
            "no escapes"
        );
        assert_eq!(
            insert_bytes("a\nb\n", false),
            None,
            "would run without bracketed paste"
        );
        let b = insert_bytes("a\nb\n", true).unwrap();
        assert_eq!(
            b, b"\x1b[200~a\rb\x1b[201~",
            "bracketed, no trailing newline"
        );
        assert!(!b.ends_with(b"\r"));
        assert_eq!(run_bytes("conf t\nint gi0/1\n"), b"conf t\rint gi0/1\r");
    }

    #[test]
    fn reply_segments() {
        let r = "Try this:\n```bash\nls -la\npwd\n```\nThen check.\n```\nunterminated";
        assert_eq!(
            segments(r),
            vec![
                Seg::Text("Try this:".into()),
                Seg::Code {
                    lang: "bash".into(),
                    body: "ls -la\npwd\n".into()
                },
                Seg::Text("Then check.".into()),
                Seg::Code {
                    lang: String::new(),
                    body: "unterminated".into()
                },
            ]
        );
        assert_eq!(segments("plain"), vec![Seg::Text("plain".into())]);
    }

    #[test]
    fn errors_are_not_sent_back() {
        let msgs = vec![
            Message {
                role: Role::User,
                text: "q".into(),
            },
            Message {
                role: Role::Error,
                text: "boom".into(),
            },
            Message {
                role: Role::User,
                text: "q2".into(),
            },
        ];
        let h = history(&msgs);
        assert_eq!(h.len(), 2);
        assert!(h.iter().all(|m| m.content != "boom"));
    }

    #[test]
    fn settings_debug_hides_the_key() {
        let f = SettingsForm {
            provider: Provider::OpenAi,
            model: "m".into(),
            base_url: String::new(),
            key: "sk-SECRET".into(),
            has_key: false,
        };
        assert!(!format!("{f:?}").contains("SECRET"));
    }

    #[test]
    fn settings_save_rules() {
        let mut f = SettingsForm {
            provider: Provider::Anthropic,
            model: String::new(),
            base_url: String::new(),
            key: String::new(),
            has_key: false,
        };
        assert!(!f.can_save());
        f.key = "sk-x".into();
        assert!(f.can_save());
        f.provider = Provider::Local;
        assert!(!f.can_save(), "local needs base URL and model");
        f.base_url = facterm_core::ai::DEFAULT_LOCAL_URL.into();
        f.model = "llama3.1".into();
        assert!(f.can_save());
        assert_eq!(
            f.config().base_url.as_deref(),
            Some(facterm_core::ai::DEFAULT_LOCAL_URL)
        );
    }
}
