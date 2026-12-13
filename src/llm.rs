//! The one chat client: an OpenAI-compatible completion plus the rewrite
//! prompt that `fix_skill` and the evolution authoring path share.
//!
//! Transport is `index::post_json` (120 s socket timeout), so an `http://` or
//! `https://` endpoint both work and TLS is verified against the shipped roots.
//! Retry policy — one retry on 429/5xx, 2 s apart — lives here so neither the
//! validator nor the analyzer has to parse an error string.
//!
//! `Chat` has one production implementation and one scripted test double; that
//! trait is the only abstraction in the crate, and it exists so the tests do
//! not need a live model endpoint.

use crate::config::Config;
use crate::index::{self, HttpError};
use crate::store::EngineError;
use serde::de::DeserializeOwned;
use std::time::Duration;

/// Delay before the single retry.
pub const RETRY_DELAY: Duration = Duration::from_secs(2);

/// One chat turn. `complete` is one attempt; retrying is `chat`'s job, so a
/// test double can script a 429 followed by a success.
pub trait Chat: Send + Sync {
    fn complete(&self, system: &str, user: &str) -> Result<String, EngineError>;
}

/// The production `Chat`, configured by `Config`.
pub struct HttpChat {
    url: String,
    model: String,
    key: String,
}

impl HttpChat {
    pub fn new(cfg: &Config) -> Self {
        Self {
            url: cfg.llm_url.trim().trim_end_matches('/').to_string(),
            model: cfg.llm_model.clone(),
            key: cfg.llm_key.clone(),
        }
    }
}

impl Chat for HttpChat {
    fn complete(&self, system: &str, user: &str) -> Result<String, EngineError> {
        if self.url.is_empty() {
            return Err(EngineError::Model("RUSTSPACE_LLM_URL is not set".into()));
        }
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
}

fn http_error(error: HttpError) -> EngineError {
    match error {
        HttpError::Status(code, body) => EngineError::Http(code, body),
        HttpError::Other(message) => EngineError::Model(message),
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
            Ok(body) => return completion_text(&body),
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

fn strip_fence(text: &str) -> &str {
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
}
