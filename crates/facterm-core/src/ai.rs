//! AI provider requests (baseline §6): building, reply parsing and error
//! messages. No I/O here; the app sends the requests.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    OpenAi,
    #[default]
    Anthropic,
    Gemini,
    Local,
}

impl Provider {
    pub const ALL: [Provider; 4] = [
        Provider::Anthropic,
        Provider::OpenAi,
        Provider::Gemini,
        Provider::Local,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Provider::OpenAi => "openai",
            Provider::Anthropic => "anthropic",
            Provider::Gemini => "gemini",
            Provider::Local => "local",
        }
    }

    pub fn from_id(s: &str) -> Provider {
        match s {
            "openai" => Provider::OpenAi,
            "gemini" => Provider::Gemini,
            "local" => Provider::Local,
            _ => Provider::Anthropic,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::OpenAi => "OpenAI",
            Provider::Anthropic => "Anthropic",
            Provider::Gemini => "Gemini",
            Provider::Local => "the local endpoint",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Provider::OpenAi => "gpt-4o-mini",
            Provider::Anthropic => "claude-sonnet-5",
            Provider::Gemini => "gemini-2.5-flash",
            Provider::Local => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AiConfig {
    pub provider: Provider,
    pub model: String,
    pub base_url: Option<String>,
}

pub const DEFAULT_LOCAL_URL: &str = "http://localhost:11434/v1";

impl AiConfig {
    pub fn model(&self) -> String {
        if self.model.trim().is_empty() {
            self.provider.default_model().to_string()
        } else {
            self.model.trim().to_string()
        }
    }

    pub fn local_base(&self) -> String {
        self.base_url
            .clone()
            .filter(|b| !b.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_LOCAL_URL.into())
            .trim_end_matches('/')
            .to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMsg {
    /// "user" or "assistant".
    pub role: String,
    pub content: String,
}

impl ChatMsg {
    pub fn user(s: &str) -> ChatMsg {
        ChatMsg {
            role: "user".into(),
            content: s.into(),
        }
    }
    pub fn assistant(s: &str) -> ChatMsg {
        ChatMsg {
            role: "assistant".into(),
            content: s.into(),
        }
    }
}

/// An HTTP POST to make. Headers may hold the API key: never log this.
pub struct HttpReq {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

pub const CHAT_PROMPT: &str = concat!(
    "You are a helpful, ethical network engineering assistant embedded in a terminal app. ",
    "Infer the device vendor and OS from the terminal context below when you can (Cisco IOS/IOS-XE/NX-OS, Juniper JunOS, Huawei VRP, Arista EOS, MikroTik RouterOS, Fortinet, HP/Aruba, etc). ",
    "When the user asks how to do something or what to run, answer with the exact CLI command(s) for that vendor in a fenced code block plus a short explanation — the UI lets them send it straight to the terminal's prompt with one click, so give a real, runnable command rather than a vague description. ",
    "If the vendor is unclear or you're not confident in the syntax, say so instead of guessing. Never invent command output you have not actually been shown. ",
    "The following is sanitized terminal output for context (secrets and public IPs are already redacted):\n\n"
);

pub const ANALYSIS_INSTRUCTIONS: &str = r#"You are a network engineering assistant that extracts structured facts from raw device terminal output (e.g. "show version", "show interfaces", "show ip interface brief", "show cdp/lldp neighbors" and similar commands across Cisco IOS/IOS-XE/NX-OS, Juniper JunOS, Huawei VRP, Arista EOS, MikroTik RouterOS, HP/Aruba, Fortinet, etc).

Respond with ONLY a single raw JSON object (no markdown code fences, no commentary before or after) matching exactly this shape:
{
  "vendor": string,
  "model": string,
  "osVersion": string,
  "hostname": string,
  "interfaces": [{ "name": string, "status": "up" | "down" | "admin-down" | "unknown", "ipAddress": string | null, "description": string | null }],
  "neighbors": [{ "localPort": string, "remoteDevice": string, "remotePort": string }],
  "notes": string[]
}

Rules:
- Only report facts actually present in the provided text. Use "unknown"/"" for a string field or [] for an array when the information isn't present — never invent data.
- "notes" is a short list of noteworthy observations for a network engineer (e.g. interfaces down, high error counters, EOL software) — omit if nothing stands out.
- IP addresses and other sensitive values may already be redacted (e.g. [REDACTED_IP]) — pass those placeholders through as-is rather than guessing a real value."#;

fn build(cfg: &AiConfig, key: &str, system: &str, msgs: &[ChatMsg], max_tokens: u32) -> HttpReq {
    let model = cfg.model();
    let json_hdr = ("Content-Type".to_string(), "application/json".to_string());
    match cfg.provider {
        Provider::OpenAi | Provider::Local => {
            let mut messages = vec![json!({"role": "system", "content": system})];
            messages.extend(
                msgs.iter()
                    .map(|m| json!({"role": m.role, "content": m.content})),
            );
            let (url, auth) = if cfg.provider == Provider::OpenAi {
                (
                    "https://api.openai.com/v1/chat/completions".to_string(),
                    true,
                )
            } else {
                (
                    format!("{}/chat/completions", cfg.local_base()),
                    !key.is_empty(),
                )
            };
            let mut headers = vec![json_hdr];
            if auth {
                headers.push(("Authorization".into(), format!("Bearer {key}")));
            }
            HttpReq {
                url,
                headers,
                body: json!({"model": model, "messages": messages, "max_tokens": max_tokens}),
            }
        }
        Provider::Anthropic => HttpReq {
            url: "https://api.anthropic.com/v1/messages".into(),
            headers: vec![
                json_hdr,
                ("x-api-key".into(), key.to_string()),
                ("anthropic-version".into(), "2023-06-01".into()),
            ],
            body: json!({
                "model": model,
                "max_tokens": max_tokens,
                "system": system,
                "messages": msgs.iter().map(|m| json!({"role": m.role, "content": m.content})).collect::<Vec<_>>(),
            }),
        },
        Provider::Gemini => HttpReq {
            url: format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={key}"
            ),
            headers: vec![json_hdr],
            body: json!({
                "systemInstruction": {"parts": [{"text": system}]},
                "contents": msgs.iter().map(|m| json!({
                    "role": if m.role == "assistant" { "model" } else { "user" },
                    "parts": [{"text": m.content}],
                })).collect::<Vec<_>>(),
                "generationConfig": {"maxOutputTokens": max_tokens},
            }),
        },
    }
}

/// A chat turn: system prompt + redacted context, then the history.
pub fn build_chat(cfg: &AiConfig, key: &str, history: &[ChatMsg], context: &str) -> HttpReq {
    build(cfg, key, &format!("{CHAT_PROMPT}{context}"), history, 1024)
}

/// Structured device analysis of (redacted) terminal output.
pub fn build_analysis(cfg: &AiConfig, key: &str, context: &str) -> HttpReq {
    let msg = ChatMsg::user(&format!("Terminal output to analyze:\n\n{context}"));
    build(cfg, key, ANALYSIS_INSTRUCTIONS, &[msg], 2048)
}

/// The reply text from a provider's JSON body.
pub fn parse_reply(provider: Provider, body: &str) -> Result<String, String> {
    let bad = || format!("{} sent a reply facterm could not read.", provider.label());
    let v: Value = serde_json::from_str(body).map_err(|_| bad())?;
    let text = match provider {
        Provider::OpenAi | Provider::Local => v["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string),
        Provider::Anthropic => v["content"].as_array().map(|parts| {
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<String>()
        }),
        Provider::Gemini => v["candidates"][0]["content"]["parts"]
            .as_array()
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<String>()
            }),
    };
    text.ok_or_else(bad)
}

/// A readable message for a failed request. `status` is `None` when the
/// server could not be reached at all.
pub fn map_error(
    provider: Provider,
    base_url: Option<&str>,
    model: &str,
    status: Option<u16>,
    body: &str,
) -> String {
    let label = provider.label();
    let local = provider == Provider::Local;
    let Some(status) = status else {
        return if local {
            format!(
                "Couldn't reach the local server at {}. Make sure it's running and the base URL is correct.",
                base_url.unwrap_or(DEFAULT_LOCAL_URL)
            )
        } else {
            format!("Couldn't reach {label}. Check your internet connection.")
        };
    };
    let api_message = serde_json::from_str::<Value>(body).ok().and_then(|v| {
        v["error"]["message"]
            .as_str()
            .or(v["message"].as_str())
            .map(str::to_string)
    });
    let key_problem = api_message
        .as_deref()
        .is_some_and(|m| m.to_lowercase().contains("api key"));
    if status == 401 || status == 403 || key_problem {
        return if local {
            format!(
                "The local server rejected the request ({status}). It may require an API key/token — check its settings."
            )
        } else {
            format!("Invalid API key for {label}. Check the key in AI settings.")
        };
    }
    if status == 404 {
        return format!(
            "Model \"{model}\" wasn't found on {label}. Check the model name in AI settings."
        );
    }
    if status == 429 {
        return format!("{label} rate limit reached. Wait a moment and try again.");
    }
    if status >= 500 {
        return format!("{label} is having issues right now. Try again shortly.");
    }
    let mut label_cap = label.to_string();
    if let Some(f) = label_cap.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    if api_message.is_none() && body.trim_start().starts_with('<') {
        return format!(
            "{label_cap} returned an unexpected web page ({status}). A proxy may be blocking it, or the URL is wrong."
        );
    }
    let detail = api_message.unwrap_or_else(|| body.chars().take(300).collect());
    format!("{label_cap} error ({status}): {detail}")
}
