use facterm_core::ai::{
    AiConfig, ChatMsg, Provider, build_analysis, build_chat, map_error, parse_reply,
};
use serde_json::{Value, json};

fn cfg(p: Provider, model: &str) -> AiConfig {
    AiConfig {
        provider: p,
        model: model.into(),
        base_url: None,
    }
}

fn hist() -> Vec<ChatMsg> {
    vec![ChatMsg::user("how do I show vlans?")]
}

#[test]
fn each_provider_request_shape() {
    let r = build_chat(&cfg(Provider::OpenAi, ""), "sk", &hist(), "ctx");
    assert_eq!(r.url, "https://api.openai.com/v1/chat/completions");
    assert!(
        r.headers
            .contains(&("Authorization".into(), "Bearer sk".into()))
    );
    assert_eq!(r.body["model"], "gpt-4o-mini");
    assert_eq!(r.body["messages"][0]["role"], "system");
    assert!(
        r.body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .ends_with("ctx")
    );
    assert_eq!(r.body["max_tokens"], 1024);

    let r = build_chat(&cfg(Provider::Anthropic, ""), "ak", &hist(), "ctx");
    assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
    assert!(r.headers.contains(&("x-api-key".into(), "ak".into())));
    assert!(
        r.headers
            .contains(&("anthropic-version".into(), "2023-06-01".into()))
    );
    assert_eq!(r.body["model"], "claude-sonnet-5");
    assert!(
        r.body["system"]
            .as_str()
            .unwrap()
            .starts_with("You are a helpful, ethical network engineering assistant")
    );
    assert_eq!(r.body["messages"][0]["role"], "user");

    let a = build_analysis(&cfg(Provider::Anthropic, "m"), "ak", "out");
    assert_eq!(a.body["max_tokens"], 2048);
    assert_eq!(
        a.body["messages"][0]["content"],
        "Terminal output to analyze:\n\nout"
    );
}

#[test]
fn gemini_key_in_url_and_roles() {
    let mut h = hist();
    h.push(ChatMsg::assistant("show vlan brief"));
    let r = build_chat(&cfg(Provider::Gemini, ""), "gk", &h, "ctx");
    assert_eq!(
        r.url,
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent?key=gk"
    );
    assert_eq!(r.body["contents"][1]["role"], "model");
    assert_eq!(r.body["generationConfig"]["maxOutputTokens"], 1024);
    assert!(r.body["systemInstruction"]["parts"][0]["text"].is_string());
}

#[test]
fn local_bearer_only_with_key() {
    let mut c = cfg(Provider::Local, "llama3");
    c.base_url = Some("http://localhost:11434/v1///".into());
    let r = build_chat(&c, "", &hist(), "ctx");
    assert_eq!(r.url, "http://localhost:11434/v1/chat/completions");
    assert!(!r.headers.iter().any(|(k, _)| k == "Authorization"));
    let r = build_chat(&c, "tok", &hist(), "ctx");
    assert!(
        r.headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer tok")
    );
}

#[test]
fn reply_paths() {
    let oa = json!({"choices":[{"message":{"content":"hi"}}]}).to_string();
    assert_eq!(parse_reply(Provider::OpenAi, &oa).unwrap(), "hi");
    let an = json!({"content":[{"type":"text","text":"yo"}]}).to_string();
    assert_eq!(parse_reply(Provider::Anthropic, &an).unwrap(), "yo");
    let ge = json!({"candidates":[{"content":{"parts":[{"text":"a"},{"text":"b"}]}}]}).to_string();
    assert_eq!(parse_reply(Provider::Gemini, &ge).unwrap(), "ab");
    assert!(parse_reply(Provider::OpenAi, "<html>").is_err());
}

#[test]
fn error_mapping_rules() {
    let m = |p, st: Option<u16>, body: &str| map_error(p, None, "m1", st, body);
    assert_eq!(
        m(Provider::OpenAi, None, ""),
        "Couldn't reach OpenAI. Check your internet connection."
    );
    assert_eq!(
        map_error(Provider::Local, Some("http://x:1/v1"), "m", None, ""),
        "Couldn't reach the local server at http://x:1/v1. Make sure it's running and the base URL is correct."
    );
    assert_eq!(
        m(Provider::Anthropic, Some(401), "{}"),
        "Invalid API key for Anthropic. Check the key in AI settings."
    );
    assert_eq!(
        m(Provider::Gemini, Some(404), "{}"),
        "Model \"m1\" wasn't found on Gemini. Check the model name in AI settings."
    );
    // §10.3: a message that merely mentions "model" is not "model not found".
    let body = json!({"error":{"message":"The model is overloaded"}}).to_string();
    assert_eq!(
        m(Provider::OpenAi, Some(400), &body),
        "OpenAI error (400): The model is overloaded"
    );
    assert_eq!(
        m(Provider::OpenAi, Some(429), "{}"),
        "OpenAI rate limit reached. Wait a moment and try again."
    );
    assert_eq!(
        m(Provider::OpenAi, Some(503), "<html>"),
        "OpenAI is having issues right now. Try again shortly."
    );
    let local401 = map_error(Provider::Local, None, "m", Some(401), "");
    assert!(local401.starts_with("The local server rejected the request (401)"));
    let _: Value = json!(null);
}

#[test]
fn html_error_body_is_not_shown_raw() {
    use facterm_core::ai::{Provider, map_error};
    let e = map_error(
        Provider::OpenAi,
        None,
        "m",
        Some(400),
        "<!DOCTYPE html><html><head><title>Blocked</title>",
    );
    assert!(!e.contains('<'), "{e}");
    assert!(e.contains("web page"), "{e}");
}
