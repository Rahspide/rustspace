//! The one chat client: an OpenAI-compatible completion plus the rewrite
//! prompt that `fix_skill` and the evolution authoring path share.
//!
//! Two wire formats, picked by `RUSTSPACE_LLM_PROTOCOL`: `/chat/completions`
//! with `Authorization: Bearer` (the default, and everything OpenAI-compatible
//! behind a gateway) or Anthropic's `/messages` with `x-api-key`, because
//! Anthropic publishes no OpenAI-compatible route.
//!
//! Transport is `index::post_json` (120 s socket timeout), so an `http://` or
//! `https://` endpoint both work and TLS is verified against the shipped roots.
//! Retry policy — one retry on 429/5xx, 2 s apart — lives here so neither the
//! validator nor the analyzer has to parse an error string.
//!
//! `Chat` has one production implementation and one scripted test double; that
//! trait is the only abstraction in the crate, and it exists so the tests do
//! not need a live model endpoint.

use crate::config::{Config, LlmProtocol};
use crate::index::{self, HttpError};
use crate::store::EngineError;
use serde::de::DeserializeOwned;
use std::time::Duration;

/// Replace every occurrence of `key` in an error message with `[REDACTED]`.
/// A provider can echo the credential in its error body; nothing we store or
/// return may carry it.
pub fn redact_key(message: &str, key: &str) -> String {
    if key.is_empty() {
        message.to_string()
    } else {
        message.replace(key, "[REDACTED]")
    }
}

/// Delay before the single retry.
pub const RETRY_DELAY: Duration = Duration::from_secs(2);

/// Anthropic's `max_tokens` is required, and the rewrite is a whole file, so
/// the default is generous but bounded.
pub const ANTHROPIC_MAX_TOKENS: u32 = 1024;

/// `anthropic-version` the `messages` request is written against.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

/// One chat turn. `complete` is one attempt; retrying is `chat`'s job, so a
/// test double can script a 429 followed by a success. `reply` turns the body
/// into text and follows the protocol; the default is the OpenAI shape.
pub trait Chat: Send + Sync {
    fn complete(&self, system: &str, user: &str) -> Result<String, EngineError>;

    fn reply(&self, body: &str) -> Result<String, EngineError> {
        completion_text(body)
    }
}

/// The production `Chat`, configured by `Config`.
pub struct HttpChat {
    url: String,
    model: String,
    key: String,
    protocol: LlmProtocol,
}

impl HttpChat {
    /// Env/config only, no settings file. Kept for callers that pin a config.
    pub fn new(cfg: &Config) -> Self {
        Self {
            url: cfg.llm_url.trim().trim_end_matches('/').to_string(),
            model: cfg.llm_model.clone(),
            key: cfg.llm_key.clone(),
            protocol: cfg.llm_protocol,
        }
    }

    /// Runtime config: settings file -> env -> defaults, re-read on every call
    /// so a dashboard change applies without restarting the service.
    pub fn effective(cfg: &Config) -> Self {
        let effective = crate::evolution::effective_llm(cfg);
        Self {
            url: effective.url.trim().trim_end_matches('/').to_string(),
            model: effective.model.clone(),
            key: effective.key().to_string(),
            protocol: effective.protocol,
        }
    }

    /// `POST {url}/chat/completions`, bearer auth.
    fn complete_openai(&self, system: &str, user: &str) -> Result<String, EngineError> {
        let payload = serde_json::json!({
            "model": self.model,
            "temperature": 0.2,
            "stream": false,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        });
        // `post_json` owns the 120 s socket timeout. The key goes only into the
        // Authorization header and never into a log line or an error message.
        index::post_json(
            &format!("{}/chat/completions", self.url),
            &payload,
            &self.key,
        )
        .map_err(http_error)
    }

    /// `POST {url}/messages`, `x-api-key` + `anthropic-version`. Their `system`
    /// is a top-level field, not a message.
    fn complete_anthropic(&self, system: &str, user: &str) -> Result<String, EngineError> {
        let mut payload = serde_json::json!({
            "model": self.model,
            "max_tokens": ANTHROPIC_MAX_TOKENS,
            "messages": [{"role": "user", "content": user}],
        });
        if !system.is_empty() {
            payload["system"] = serde_json::Value::String(system.to_string());
        }
        let headers = vec![
            ("x-api-key".to_string(), self.key.clone()),
            (
                "anthropic-version".to_string(),
                ANTHROPIC_VERSION.to_string(),
            ),
        ];
        index::post_json_headers(&format!("{}/messages", self.url), &payload, headers)
            .map_err(anthropic_error)
    }
}

impl Chat for HttpChat {
    fn complete(&self, system: &str, user: &str) -> Result<String, EngineError> {
        if self.url.is_empty() {
            return Err(EngineError::Model("RUSTSPACE_LLM_URL is not set".into()));
        }
        match self.protocol {
            LlmProtocol::Openai => self.complete_openai(system, user),
            LlmProtocol::Anthropic => self.complete_anthropic(system, user),
        }
    }

    fn reply(&self, body: &str) -> Result<String, EngineError> {
        match self.protocol {
            LlmProtocol::Openai => completion_text(body),
            LlmProtocol::Anthropic => anthropic_text(body),
        }
    }
}

fn http_error(error: HttpError) -> EngineError {
    match error {
        HttpError::Status(code, body) => EngineError::Http(code, body),
        // Same wording the read used to produce: the model endpoint answered
        // with more than the client will buffer.
        HttpError::TooLarge(limit) => {
            EngineError::Model(format!("response body is over the {limit} byte limit"))
        }
        HttpError::Other(message) => EngineError::Model(message),
    }
}

/// Anthropic's error body is `{"type":"error","error":{"type":…,"message":…}}`.
/// The readable pair replaces the raw body; the status code still drives the
/// retry decision. Neither the key nor the request ever reaches this text.
fn anthropic_error(error: HttpError) -> EngineError {
    let HttpError::Status(code, body) = error else {
        return http_error(error);
    };
    let parsed: Option<serde_json::Value> = serde_json::from_str(&body).ok();
    let field = |name: &str| {
        parsed
            .as_ref()
            .and_then(|v| v.pointer(&format!("/error/{name}")))
            .and_then(serde_json::Value::as_str)
    };
    match (field("type"), field("message")) {
        (Some(kind), Some(message)) => EngineError::Http(code, format!("{kind}: {message}")),
        _ => EngineError::Http(code, body),
    }
}

/// One turn with the retry policy: a second attempt after a 429 or a 5xx,
/// never after anything else and never a third time. The retry sleeps on the
/// calling thread, so an async caller must run this inside
/// `spawn_blocking` (as `fix_skill` and `report_task_result` do). Tests call
/// this with a zero delay to stay fast.
fn chat_with_delay(
    chat: &dyn Chat,
    system: &str,
    user: &str,
    delay: Duration,
) -> Result<String, EngineError> {
    let mut attempt = 0;
    loop {
        match chat.complete(system, user) {
            Ok(body) => return chat.reply(&body),
            Err(error) if attempt == 0 && retryable(&error) => {
                attempt = 1;
                std::thread::sleep(delay);
            }
            Err(error) => return Err(error),
        }
    }
}

pub fn chat(chat: &dyn Chat, system: &str, user: &str) -> Result<String, EngineError> {
    chat_with_delay(chat, system, user, RETRY_DELAY)
}

fn retryable(error: &EngineError) -> bool {
    matches!(error, EngineError::Http(code, _) if *code == 429 || (500..600).contains(code))
}

/// One typed JSON reply, for the analyzer and the validator. A whole-file code
/// fence around the object is stripped; nothing else is tolerated.
pub fn chat_json<T: DeserializeOwned>(
    chat: &dyn Chat,
    system: &str,
    user: &str,
) -> Result<T, EngineError> {
    let raw = self::chat(chat, system, user)?;
    let text = strip_fence(&raw);
    serde_json::from_str(text)
        .map_err(|e| EngineError::Model(format!("model returned unreadable JSON: {e}")))
}

pub(crate) fn strip_fence(text: &str) -> &str {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    rest.strip_suffix("```").unwrap_or(rest).trim()
}

/// The whole-file rewrite. Empty output is a model failure, not a valid edit.
pub fn rewrite_skill(
    chat: &dyn Chat,
    original: &str,
    direction: &str,
) -> Result<String, EngineError> {
    let text = self::chat(chat, SYSTEM_PROMPT, &user_prompt(original, direction))?;
    if text.trim().is_empty() {
        return Err(EngineError::Model("model returned an empty rewrite".into()));
    }
    Ok(text)
}

pub const SYSTEM_PROMPT: &str = "You rewrite a single SKILL.md file. You output only \
the complete rewritten file: it starts with the YAML frontmatter delimiter line \
`---`. No commentary, no preamble, no trailing explanation, and never wrap the \
file in a code fence.";

/// The direction survives verbatim: it is the caller's instruction, and the
/// rules only constrain how the file around it may change.
pub fn user_prompt(original: &str, direction: &str) -> String {
    format!(
        "Apply exactly this direction to the SKILL.md below.\n\n\
         Direction: {direction}\n\n\
         Rules: keep every frontmatter key and each key's value type as they are; \
         keep the document's structure (headings, ordering, conventions); change \
         only what the direction asks for; keep the same language the file is \
         written in.\n\n\
         Rewrite, do not summarize: keep every section, example and caveat the \
         direction does not touch, and output the whole file. The result should be \
         about as long as the input plus the new content, never shorter.\n\n\
         ---BEGIN SKILL.md---\n{original}\n---END SKILL.md---\n\n\
         Output the complete rewritten file only."
    )
}

/// The reply text from either a plain chat-completion object or an SSE stream.
fn completion_text(body: &str) -> Result<String, EngineError> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        let value: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|e| EngineError::Model(format!("model returned unreadable JSON: {e}")))?;
        let content = value
            .pointer("/choices/0/message/content")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                EngineError::Model(format!(
                    "model returned no message content: {:.200}",
                    trimmed
                ))
            })?;
        return non_empty(content);
    }

    // SSE: one `data: {...}` object per line, `[DONE]` ends the stream. The
    // request asks for `stream:false`, but a gateway may stream anyway.
    let mut out = String::new();
    let mut saw_event = false;
    for line in trimmed.lines() {
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(data) else {
            continue;
        };
        saw_event = true;
        let fragment = value
            .pointer("/choices/0/delta/content")
            .or_else(|| value.pointer("/choices/0/message/content"))
            .and_then(serde_json::Value::as_str);
        if let Some(fragment) = fragment {
            out.push_str(fragment);
        }
    }
    if !saw_event {
        return Err(EngineError::Model(format!(
            "model returned unreadable JSON: {:.200}",
            trimmed
        )));
    }
    non_empty(&out)
}

/// The reply text from Anthropic's `messages` object: `content` is a list of
/// blocks and only `text` blocks carry the answer. Code-fence stripping is the
/// caller's job, as for OpenAI.
fn anthropic_text(body: &str) -> Result<String, EngineError> {
    let trimmed = body.trim();
    let value: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| EngineError::Model(format!("model returned unreadable JSON: {e}")))?;
    let blocks = value
        .get("content")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            EngineError::Model(format!("model returned no content: {:.200}", trimmed))
        })?;
    let mut out = String::new();
    for block in blocks {
        if block.get("type").and_then(serde_json::Value::as_str) == Some("text")
            && let Some(text) = block.get("text").and_then(serde_json::Value::as_str)
        {
            out.push_str(text);
        }
    }
    non_empty(&out)
}

fn non_empty(text: &str) -> Result<String, EngineError> {
    if text.trim().is_empty() {
        return Err(EngineError::Model("model returned an empty rewrite".into()));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A `Chat` that answers from a script and remembers what it was asked.
    struct Scripted {
        replies: Mutex<Vec<Result<String, EngineError>>>,
        calls: AtomicUsize,
        prompts: Mutex<Vec<(String, String)>>,
    }

    impl Scripted {
        fn new(replies: Vec<Result<String, EngineError>>) -> Self {
            Self {
                replies: Mutex::new(replies),
                calls: AtomicUsize::new(0),
                prompts: Mutex::new(Vec::new()),
            }
        }
    }

    impl Chat for Scripted {
        fn complete(&self, system: &str, user: &str) -> Result<String, EngineError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.prompts
                .lock()
                .unwrap()
                .push((system.to_string(), user.to_string()));
            self.replies.lock().unwrap().remove(0)
        }
    }

    fn json_reply(content: &str) -> String {
        serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": content}}]
        })
        .to_string()
    }

    /// A key shaped like a real one, so a leaked copy is obvious in an assertion.
    const KEY: &str = "llm-key-do-not-print";

    /// One-shot HTTP/1.1 server on 127.0.0.1: `reply` is the raw answer and
    /// the second value collects each request, so a test can assert on the
    /// path, the headers and the body.
    fn serve(reply: &str) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let reply = reply.to_string();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            // Read the head, then exactly Content-Length bytes.
            loop {
                let Ok(n) = stream.read(&mut buf) else { return };
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&request).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
            }
            sink.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request).to_string());
            let _ = stream.write_all(reply.as_bytes());
        });
        (format!("http://{addr}"), seen)
    }

    fn http(status: u16, body: &str) -> String {
        format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn chat_at(url: &str, protocol: LlmProtocol) -> HttpChat {
        HttpChat::new(&Config {
            llm_url: url.into(),
            llm_model: "mock-model".into(),
            llm_key: KEY.into(),
            llm_protocol: protocol,
            ..Config::from_env()
        })
    }

    /// The request a test captured: head, body.
    fn seen_request(seen: &std::sync::Arc<Mutex<Vec<String>>>) -> (String, String) {
        let request = seen.lock().unwrap()[0].clone();
        let (head, body) = request.split_once("\r\n\r\n").unwrap_or((&request, ""));
        (head.to_string(), body.to_string())
    }

    #[test]
    fn openai_reply_goes_to_chat_completions_with_a_bearer() {
        let (url, seen) = serve(&http(200, &json_reply("hello")));
        let chat = chat_at(&url, LlmProtocol::Openai);
        assert_eq!(
            chat_with_delay(&chat, "sys", "hi", Duration::ZERO).unwrap(),
            "hello"
        );
        let (head, body) = seen_request(&seen);
        assert!(
            head.starts_with("POST /chat/completions HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(
            head.contains(&format!("Authorization: Bearer {KEY}")),
            "{head}"
        );
        assert!(body.contains("\"messages\""), "{body}");
    }

    #[test]
    fn anthropic_reply_goes_to_messages_with_its_own_headers() {
        let reply = r#"{"content":[{"type":"text","text":"---\nname: demo\n"},{"type":"text","text":"---\n\nbody\n"}],"stop_reason":"end_turn"}"#;
        let (url, seen) = serve(&http(200, reply));
        let chat = chat_at(&url, LlmProtocol::Anthropic);
        assert_eq!(
            chat_with_delay(&chat, "SYSTEM", "USER", Duration::ZERO).unwrap(),
            "---\nname: demo\n---\n\nbody\n",
            "text blocks are joined in order"
        );
        let (head, body) = seen_request(&seen);
        assert!(head.starts_with("POST /messages HTTP/1.1\r\n"), "{head}");
        assert!(head.contains(&format!("x-api-key: {KEY}")), "{head}");
        assert!(
            head.contains(&format!("anthropic-version: {ANTHROPIC_VERSION}")),
            "{head}"
        );
        assert!(
            !head.to_ascii_lowercase().contains("authorization"),
            "no bearer on the anthropic path: {head}"
        );
        let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["model"], "mock-model");
        assert_eq!(payload["max_tokens"], ANTHROPIC_MAX_TOKENS);
        assert_eq!(payload["system"], "SYSTEM");
        assert_eq!(
            payload["messages"],
            serde_json::json!([{"role": "user", "content": "USER"}])
        );
    }

    #[test]
    fn anthropic_error_reports_their_type_and_message() {
        let reply = r#"{"type":"error","error":{"type":"invalid_request_error","message":"max_tokens: 999999 > 64000"}}"#;
        let (url, _seen) = serve(&http(400, reply));
        let chat = chat_at(&url, LlmProtocol::Anthropic);
        match chat_with_delay(&chat, "s", "u", Duration::ZERO) {
            Err(EngineError::Http(400, message)) => {
                assert!(message.contains("invalid_request_error"), "{message}");
                assert!(message.contains("max_tokens: 999999"), "{message}");
                assert!(!message.contains(KEY), "the key must not leak: {message}");
            }
            other => panic!("expected a 400 with their message, got {other:?}"),
        }
    }

    #[test]
    fn anthropic_empty_content_is_an_error() {
        for reply in [
            r#"{"content":[],"stop_reason":"max_tokens"}"#,
            r#"{"content":[{"type":"tool_use","id":"x"}],"stop_reason":"tool_use"}"#,
        ] {
            let (url, _seen) = serve(&http(200, reply));
            let chat = chat_at(&url, LlmProtocol::Anthropic);
            assert!(
                chat_with_delay(&chat, "s", "u", Duration::ZERO).is_err(),
                "no text block in {reply} must not pass as a rewrite"
            );
        }
    }

    #[test]
    fn rewrite_prompt_preserves_the_direction() {
        let chat = Scripted::new(vec![Ok(json_reply("---\nname: demo\n---\n\nbody\n"))]);
        rewrite_skill(
            &chat,
            "---\nname: demo\n---\n\nold\n",
            "add a rollback step",
        )
        .expect("rewrite");

        let prompts = chat.prompts.lock().unwrap();
        let (system, user) = &prompts[0];
        assert!(system.contains("SKILL.md"));
        assert!(user.contains("Direction: add a rollback step"));
        assert!(user.contains("---BEGIN SKILL.md---"));
        assert!(user.contains("old"));
    }

    #[test]
    fn response_parser_handles_plain_json() {
        assert_eq!(
            completion_text(&json_reply("hello")).unwrap(),
            "hello".to_string()
        );
        assert!(completion_text("{\"choices\": []}").is_err());
        assert!(completion_text(&json_reply(" ")).is_err());
    }

    #[test]
    fn response_parser_handles_sse() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"---\\nname: demo\\n\"}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"---\\n\\nbody\\n\"}}]}\n\n\
                    data: [DONE]\n";
        assert_eq!(
            completion_text(body).unwrap(),
            "---\nname: demo\n---\n\nbody\n"
        );
    }

    #[test]
    fn retries_once_on_429_and_5xx() {
        let chat = Scripted::new(vec![
            Err(EngineError::Http(429, "slow down".into())),
            Ok(json_reply("done")),
        ]);
        let out = chat_with_delay(&chat, "s", "u", Duration::ZERO).unwrap();
        assert_eq!(out, "done");
        assert_eq!(chat.calls.load(Ordering::SeqCst), 2);

        let chat = Scripted::new(vec![
            Err(EngineError::Http(503, "unavailable".into())),
            Ok(json_reply("done")),
        ]);
        assert_eq!(
            chat_with_delay(&chat, "s", "u", Duration::ZERO).unwrap(),
            "done"
        );

        // Two failures in a row stop after the second attempt.
        let chat = Scripted::new(vec![
            Err(EngineError::Http(500, "boom".into())),
            Err(EngineError::Http(500, "boom".into())),
        ]);
        assert!(chat_with_delay(&chat, "s", "u", Duration::ZERO).is_err());
        assert_eq!(chat.calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn chat_json_strips_one_whole_file_fence() {
        let chat = Scripted::new(vec![Ok(json_reply("```json\n{\"ok\": true}\n```"))]);
        let value: serde_json::Value = chat_json(&chat, "s", "u").unwrap();
        assert_eq!(value["ok"], true);
    }

    #[test]
    fn effective_chat_reads_the_settings_file_over_env() {
        let (url, seen) = serve(&http(200, &json_reply("from-file")));
        let dir = std::env::temp_dir().join(crate::store::mint_id("llm_effective", "file"));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::from_env();
        cfg.evolution_root = dir.join("evolution");
        cfg.llm_url = "http://env.invalid/v1".into();
        cfg.llm_model = "env-model".into();
        cfg.llm_key = "env-key".into();
        cfg.llm_protocol = LlmProtocol::Anthropic;
        let path = crate::evolution::settings_path(&cfg.evolution_root);
        crate::evolution::apply_llm_patch(
            &cfg,
            &path,
            &crate::evolution::LlmSettingsPatch {
                protocol: Some(Some("openai".into())),
                url: Some(Some(url)),
                model: Some(Some("file-model".into())),
                key: Some(KEY.into()),
                ..crate::evolution::LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let chat = HttpChat::effective(&cfg);
        assert_eq!(
            chat_with_delay(&chat, "sys", "hi", Duration::ZERO).unwrap(),
            "from-file"
        );
        let (head, body) = seen_request(&seen);
        assert!(
            head.starts_with("POST /chat/completions HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(
            head.contains(&format!("Authorization: Bearer {KEY}")),
            "{head}"
        );
        assert!(body.contains("\"model\":\"file-model\""), "{body}");
        // `new` still follows the passed config only.
        assert_eq!(HttpChat::new(&cfg).url, "http://env.invalid/v1");
        std::fs::remove_dir_all(&dir).ok();
    }
}
