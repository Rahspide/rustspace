//! Three cloud API reads over plain HTTP, against the address the operator set.
//!
//! The wire protocol is the OpenSpace cloud API v2 — a compatibility target
//! taken from `openspace/cloud/client.py` + `base.py` + `transport.py`, not a
//! service this build points at. The base URL is `RUSTSPACE_CLOUD_URL`, and
//! the paths are `smoke()` (`GET /api/v2/smoke`), `search_skills()` (`POST
//! /api/v2/skills/search`), `fetch_cloud_skill()` (`GET /api/v2/skills/{id}`).
//! `X-API-Key` carries the credential only when one is configured; error
//! bodies keep the server's own shape (`code|error_code|error|type`,
//! `message|detail`, `retryable`, `field_errors`, `suggested_action`,
//! `request_id`).
//!
//! Not ported: bundles, uploads, packages, telemetry, local mapping.
//! The key is never logged and never echoed: only its presence is reported.

use crate::config::Config;
use crate::index::{HttpRequest, HttpResponse, http_request};
use rmcp::model::JsonObject;
use serde_json::{Value, json};
use std::time::Duration;

/// Same bound as the original client's JSON calls.
pub(crate) const CLOUD_TIMEOUT: Duration = Duration::from_secs(30);
/// `V2_RECALL_SEARCH_MAX_LIMIT`.
pub(crate) const SEARCH_MAX_LIMIT: i64 = 50;
const USER_AGENT: &str = "RustSpace-Client/0.1";

/// `{base}/api/v2{path}`, base trimmed of trailing slashes.
pub(crate) fn api_url(base: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    format!("{base}/api/v2{path}")
}

/// A failed call: the HTTP status (0 when nothing answered) and the payload.
struct Failure {
    status: u16,
    payload: String,
}

fn call(
    cfg: &Config,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<HttpResponse, Failure> {
    let url = api_url(&cfg.cloud_url, path);
    let mut headers = vec![
        ("User-Agent".to_string(), USER_AGENT.to_string()),
        ("Accept".to_string(), "application/json".to_string()),
    ];
    // Optional: a server the operator runs may ask for no key at all.
    if !cfg.cloud_api_key.is_empty() {
        headers.push(("X-API-Key".to_string(), cfg.cloud_api_key.clone()));
    }
    let payload = body.map(|v| v.to_string());
    if payload.is_some() {
        headers.push(("Content-Type".to_string(), "application/json".to_string()));
    }
    let response = http_request(&HttpRequest {
        method,
        url: &url,
        headers,
        body: payload.as_deref().map(str::as_bytes),
        timeout: CLOUD_TIMEOUT,
    })
    .map_err(|e| Failure {
        status: 0,
        payload: local_error(&e.to_string()),
    })?;
    if !(200..300).contains(&response.status) {
        return Err(Failure {
            status: response.status,
            payload: error_payload(&response),
        });
    }
    Ok(response)
}

/// The response body as JSON, or an error payload when it is not JSON.
fn json_body(response: &HttpResponse) -> Result<Value, Failure> {
    let text = String::from_utf8_lossy(&response.body);
    serde_json::from_str(&text).map_err(|_| Failure {
        status: response.status,
        payload: json!({
            "status": "error",
            "code": "CLOUD_NON_JSON_RESPONSE",
            "message": format!(
                "cloud answered HTTP {} with a body that is not JSON ({} bytes): check that \
                 RUSTSPACE_CLOUD_URL points at the OpenSpace API, not at a proxy error page",
                response.status,
                response.body.len()
            ),
            "status_code": response.status,
            "retryable": false,
            "body": response.text(200),
        })
        .to_string(),
    })
}

/// The body as JSON, or the error payload to return as is.
fn json_or_error(response: &HttpResponse) -> String {
    match json_body(response) {
        Ok(value) => value.to_string(),
        Err(failure) => failure.payload,
    }
}

/// Local failure (no server answer at all).
fn local_error(message: &str) -> String {
    json!({
        "status": "error",
        "code": "CLOUD_UNAVAILABLE",
        "message": message,
        "retryable": true,
    })
    .to_string()
}

fn first_text<'a>(values: &[Option<&'a Value>]) -> Option<&'a str> {
    values
        .iter()
        .flatten()
        .find_map(|v| v.as_str().filter(|s| !s.is_empty()))
}

/// `_structured_error_from_response`: keep the server's error shape, with the
/// status and `retryable` derived when the body is silent.
fn error_payload(response: &HttpResponse) -> String {
    let body = String::from_utf8_lossy(&response.body).to_string();
    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let mut fields = parsed.as_object().cloned().unwrap_or_default();
    if let Some(Value::Object(inner)) = fields.get("error").cloned() {
        fields.extend(inner);
    }
    let code = first_text(&[
        fields.get("code"),
        fields.get("error_code"),
        fields.get("error"),
        fields.get("type"),
    ])
    .map(str::to_owned);
    let message = first_text(&[fields.get("message"), fields.get("detail")])
        .map(str::to_owned)
        .unwrap_or_else(|| format!("cloud request failed with HTTP {}", response.status));
    let retryable = fields
        .get("retryable")
        .and_then(Value::as_bool)
        .unwrap_or(response.status >= 500);
    let request_id = first_text(&[fields.get("request_id"), fields.get("trace_id")])
        .map(str::to_owned)
        .or_else(|| response.header("x-request-id").map(str::to_owned));

    let mut payload = serde_json::Map::new();
    payload.insert("status".into(), json!("error"));
    payload.insert("status_code".into(), json!(response.status));
    if let Some(code) = code {
        payload.insert("code".into(), json!(code));
    }
    payload.insert("message".into(), json!(message));
    if retryable {
        payload.insert("retryable".into(), json!(true));
    }
    if let Some(field_errors) = fields.get("field_errors") {
        payload.insert("field_errors".into(), field_errors.clone());
    }
    if let Some(action) = first_text(&[fields.get("suggested_action"), fields.get("action")]) {
        payload.insert("suggested_action".into(), json!(action));
    }
    if let Some(request_id) = request_id {
        payload.insert("request_id".into(), json!(request_id));
    }
    // The raw body is short and key-free; it is what an operator needs when the
    // server answers HTML or an empty page.
    if parsed.is_null() && !body.trim().is_empty() {
        payload.insert("body".into(), json!(response.text(200)));
    }
    Value::Object(payload).to_string()
}

/// `verification`: `GET /smoke`, answering `ok`, the status code, a short body.
pub(crate) fn verify_key(cfg: &Config) -> String {
    match call(cfg, "GET", "/smoke", None) {
        Ok(response) => json!({
            "status": "success",
            "action": "verify_agent_key",
            "ok": true,
            "method": "v2_smoke",
            "key_configured": !cfg.cloud_api_key.is_empty(),
            "response_code": response.status,
            "body": response.text(500),
        })
        .to_string(),
        Err(failure) if matches!(failure.status, 401 | 403) => json!({
            "status": "error",
            "action": "verify_agent_key",
            "ok": false,
            "message": "сервер отклонил запрос (401/403): the server rejected the request; \
                        set RUSTSPACE_CLOUD_API_KEY if it requires one",
            "key_configured": !cfg.cloud_api_key.is_empty(),
            "response_code": failure.status,
            "response": serde_json::from_str::<Value>(&failure.payload).unwrap_or(Value::Null),
        })
        .to_string(),
        Err(failure) => failure.payload,
    }
}

/// `POST /skills/search`. `limit` is clamped to 1..=50 like the original.
pub(crate) fn search_skills(cfg: &Config, args: &JsonObject) -> String {
    let Some(query) = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|q| !q.is_empty())
    else {
        return local_error("query is required for action search_skills");
    };
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(8)
        .clamp(1, SEARCH_MAX_LIMIT);
    let audience = args
        .get("audience")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("requester_visible");
    let artifact_filter = args
        .get("artifact_filter")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("downloadable_only");

    let mut body = json!({
        "request_id": format!("skill-search-{}", random_hex()),
        "query": query,
        "audience": audience,
        "limit": limit,
        "artifact_filter": artifact_filter,
    });
    if let Some(package_id) = args
        .get("package_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        body["package_id"] = json!(package_id);
    }

    match call(cfg, "POST", "/skills/search", Some(&body)) {
        Ok(response) => json_or_error(&response),
        Err(failure) => failure.payload,
    }
}

/// `GET /skills/{cloud_skill_id}`.
pub(crate) fn fetch_skill_detail(cfg: &Config, args: &JsonObject) -> String {
    let Some(id) = args
        .get("cloud_skill_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return local_error("cloud_skill_id is required for action fetch_skill_detail");
    };
    let path = format!("/skills/{}", percent_encode(id));
    match call(cfg, "GET", &path, None) {
        Ok(response) => json_or_error(&response),
        Err(failure) => failure.payload,
    }
}

/// `urllib.parse.quote(value, safe="")`: unreserved characters stay as they are.
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A request id needs no cryptographic strength: only uniqueness hints.
fn random_hex() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{nanos:x}{:x}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CloudMode;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const KEY: &str = "cloud-key-do-not-print";

    /// What the mock answered, so a test can assert on the request bytes.
    #[derive(Clone, Default)]
    struct Seen {
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl Seen {
        fn last(&self) -> String {
            self.requests
                .lock()
                .unwrap()
                .last()
                .cloned()
                .unwrap_or_default()
        }
        fn body(&self) -> String {
            let last = self.last();
            last.split_once("\r\n\r\n")
                .map(|(_, body)| body.to_string())
                .unwrap_or_default()
        }
    }

    /// One-shot HTTP server on 127.0.0.1. `reply` is the raw answer; `None`
    /// accepts the connection and then says nothing, so the client times out.
    fn serve(reply: Option<String>, seen: Seen) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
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
                seen.requests
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request).to_string());
                match reply.clone() {
                    Some(reply) => {
                        let _ = stream.write_all(reply.as_bytes());
                    }
                    // Hold the connection open past the client's bound.
                    None => std::thread::sleep(Duration::from_secs(2)),
                }
                // Dropping the stream closes it: end of body for the client.
            }
        });
        format!("http://{addr}")
    }

    fn http(status: u16, body: &str) -> String {
        format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn cfg(url: &str, key: &str) -> Config {
        Config {
            cloud_mode: CloudMode::Live,
            cloud_api_key: key.into(),
            cloud_url: url.into(),
            cloud_agent_name: crate::config::DEFAULT_CLOUD_AGENT_NAME.into(),
            legacy_store: None,
            ..Config::from_env()
        }
    }

    fn args(value: Value) -> JsonObject {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn verify_key_reports_success_and_the_short_body() {
        let seen = Seen::default();
        let url = serve(
            Some(http(200, r#"{"ok":true,"principal":"agent-x"}"#)),
            seen.clone(),
        );
        let out: Value = serde_json::from_str(&verify_key(&cfg(&url, KEY))).unwrap();
        assert_eq!(out["status"], "success");
        assert_eq!(out["ok"], true);
        assert_eq!(out["response_code"], 200);
        assert!(out["body"].as_str().unwrap().contains("agent-x"));
        assert!(!out.to_string().contains(KEY), "{out}");
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/smoke HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains(&format!("X-API-Key: {KEY}")), "{request}");
        assert!(
            request.contains("User-Agent: RustSpace-Client/0.1"),
            "{request}"
        );
    }

    #[test]
    fn verify_key_reports_401_and_403_neutrally() {
        for status in [401, 403] {
            let seen = Seen::default();
            let url = serve(
                Some(http(
                    status,
                    r#"{"code":"UNAUTHORIZED","message":"denied"}"#,
                )),
                seen,
            );
            let out: Value = serde_json::from_str(&verify_key(&cfg(&url, KEY))).unwrap();
            assert_eq!(out["ok"], false);
            assert_eq!(out["response_code"], status);
            let message = out["message"].as_str().unwrap();
            assert!(
                message.contains("сервер отклонил запрос (401/403)"),
                "{out}"
            );
            assert!(!message.contains(KEY), "{out}");
        }
    }

    #[test]
    fn no_key_means_no_authorization_header() {
        let seen = Seen::default();
        let url = serve(Some(http(200, r#"{"ok":true}"#)), seen.clone());
        let out: Value = serde_json::from_str(&verify_key(&cfg(&url, ""))).unwrap();
        assert_eq!(out["ok"], true);
        assert_eq!(out["key_configured"], false);
        let request = seen.last();
        assert!(
            !request.to_ascii_lowercase().contains("x-api-key"),
            "no key header without a key: {request}"
        );
        assert!(
            !request.to_ascii_lowercase().contains("authorization"),
            "{request}"
        );

        // With a key the header is there, and only then.
        let seen = Seen::default();
        let url = serve(Some(http(200, r#"{"ok":true}"#)), seen.clone());
        let out: Value = serde_json::from_str(&verify_key(&cfg(&url, KEY))).unwrap();
        assert_eq!(out["key_configured"], true);
        assert!(seen.last().contains(&format!("X-API-Key: {KEY}")));
    }

    #[test]
    fn no_url_means_no_request_and_no_endpoint_in_the_answer() {
        // `mode=live` without a URL is a configuration answer, never a call to
        // anything baked into this build.
        let out: Value = serde_json::from_str(&verify_key(&cfg("", KEY))).unwrap();
        assert_eq!(out["code"], "CLOUD_UNAVAILABLE");
        let message = out["message"].as_str().unwrap();
        assert!(message.contains("not an absolute URL"), "{message}");
        assert!(
            !out.to_string().contains("://"),
            "no endpoint is named: {out}"
        );
    }

    #[test]
    fn search_sends_the_documented_body_and_returns_results_as_is() {
        let seen = Seen::default();
        let answer = r#"{"results":[{"cloud_skill_id":"cs_1","title":"T","score":0.5}],"audience":"requester_visible","root_package_id":"pk_1","skill_search_id":"ss_1","requested_mode":"semantic","served_mode":"lexical","semantic_status":"degraded","fallback_reason":"no_embedding"}"#;
        let url = serve(Some(http(200, answer)), seen.clone());
        let out: Value = serde_json::from_str(&search_skills(
            &cfg(&url, KEY),
            &args(json!({
                "action": "search_skills",
                "query": "validate csv",
                "limit": 99,
                "audience": "requester_visible",
                "artifact_filter": "all",
                "package_id": "pk_1",
            })),
        ))
        .unwrap();
        assert_eq!(out["results"][0]["cloud_skill_id"], "cs_1");
        assert_eq!(out["served_mode"], "lexical");

        let request = seen.last();
        assert!(
            request.starts_with("POST /api/v2/skills/search HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.contains("Content-Type: application/json"),
            "{request}"
        );
        let body: Value = serde_json::from_str(&seen.body()).unwrap();
        assert_eq!(body["query"], "validate csv");
        assert_eq!(body["limit"], 50, "limit is clamped to 50");
        assert_eq!(body["artifact_filter"], "all");
        assert_eq!(body["package_id"], "pk_1");
        assert_eq!(body["audience"], "requester_visible");
        assert!(
            body["request_id"]
                .as_str()
                .unwrap()
                .starts_with("skill-search-")
        );
    }

    #[test]
    fn search_sends_no_package_id_when_unset() {
        let seen = Seen::default();
        let url = serve(Some(http(200, r#"{"results":[]}"#)), seen.clone());
        let _ = search_skills(&cfg(&url, KEY), &args(json!({"query": "x"})));
        let body: Value = serde_json::from_str(&seen.body()).unwrap();
        assert!(body.get("package_id").is_none(), "{body}");
        assert_eq!(
            body["artifact_filter"], "downloadable_only",
            "schema default"
        );
        assert_eq!(body["limit"], 8, "schema default");
    }

    #[test]
    fn server_error_bodies_keep_their_shape() {
        let seen = Seen::default();
        let url = serve(
            Some(http(
                500,
                r#"{"error":{"code":"INTERNAL","message":"boom"},"request_id":"rq_1","retryable":false}"#,
            )),
            seen,
        );
        let out: Value = serde_json::from_str(&search_skills(
            &cfg(&url, KEY),
            &args(json!({"query": "x"})),
        ))
        .unwrap();
        assert_eq!(out["status"], "error");
        assert_eq!(out["status_code"], 500);
        assert_eq!(out["code"], "INTERNAL");
        assert_eq!(out["message"], "boom");
        assert_eq!(out["request_id"], "rq_1");
        assert!(out.get("retryable").is_none(), "server said not retryable");
    }

    #[test]
    fn a_non_json_answer_is_an_error_payload_not_text() {
        let seen = Seen::default();
        let url = serve(
            Some(
                "HTTP/1.1 200 X\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\n<html"
                    .into(),
            ),
            seen,
        );
        let out: Value = serde_json::from_str(&search_skills(
            &cfg(&url, KEY),
            &args(json!({"query": "x"})),
        ))
        .unwrap();
        assert_eq!(out["code"], "CLOUD_NON_JSON_RESPONSE");
        assert_eq!(out["status_code"], 200);
        assert!(
            out["message"].as_str().unwrap().contains("not JSON"),
            "{out}"
        );
    }

    #[test]
    fn a_silent_server_is_a_timeout_error() {
        let seen = Seen::default();
        let url = serve(None, seen);
        let config = cfg(&url, KEY);
        // The client's own 30 s bound would stall the suite; shorten only here.
        let started = std::time::Instant::now();
        let payload = call_with_timeout(&config, Duration::from_millis(300));
        let out: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(out["code"], "CLOUD_UNAVAILABLE");
        assert!(
            out["message"].as_str().unwrap().contains("timeout"),
            "{out}"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// `call` with the timeout swapped, so the test does not wait 30 s.
    fn call_with_timeout(cfg: &Config, timeout: Duration) -> String {
        let url = api_url(&cfg.cloud_url, "/smoke");
        match http_request(&HttpRequest {
            method: "GET",
            url: &url,
            headers: vec![("X-API-Key".into(), cfg.cloud_api_key.clone())],
            body: None,
            timeout,
        }) {
            Ok(response) => json!({"status":"success","response_code":response.status}).to_string(),
            Err(e) => local_error(&e.to_string()),
        }
    }

    #[test]
    fn chunked_and_content_length_bodies_both_decode() {
        let seen = Seen::default();
        let chunked = "HTTP/1.1 200 X\r\nTransfer-Encoding: chunked\r\n\r\n\
                       6\r\n{\"ok\":\r\nB\r\ntrue,\"n\":1}\r\n0\r\n\r\n";
        let url = serve(Some(chunked.to_string()), seen);
        let out: Value = serde_json::from_str(&fetch_skill_detail(
            &cfg(&url, KEY),
            &args(json!({"cloud_skill_id": "cs_1"})),
        ))
        .unwrap();
        assert_eq!(out["ok"], true);
        assert_eq!(out["n"], 1);
    }

    #[test]
    fn detail_encodes_the_id_and_reads_the_documented_fields() {
        let seen = Seen::default();
        let answer = r#"{"authored_metadata":{"name":"csv-check","description":"Checks rows"},"title":"T","summary":"S","package_id":"pk_1","package_path":"root/a","manifest_hash":"mh_1"}"#;
        let url = serve(Some(http(200, answer)), seen.clone());
        let out: Value = serde_json::from_str(&fetch_skill_detail(
            &cfg(&url, KEY),
            &args(json!({"action": "fetch_skill_detail", "cloud_skill_id": "cs_1/a b"})),
        ))
        .unwrap();
        assert_eq!(out["authored_metadata"]["name"], "csv-check");
        assert_eq!(out["manifest_hash"], "mh_1");
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/skills/cs_1%2Fa%20b HTTP/1.1\r\n"),
            "{request}"
        );
    }

    #[test]
    fn missing_arguments_are_errors_and_never_a_request() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        let config = cfg(&url, KEY);
        for payload in [
            search_skills(&config, &args(json!({"query": "  "}))),
            fetch_skill_detail(&config, &args(json!({}))),
        ] {
            let out: Value = serde_json::from_str(&payload).unwrap();
            assert_eq!(out["status"], "error");
        }
        assert!(seen.last().is_empty(), "no request reached the server");
    }

    #[test]
    fn https_is_refused_with_a_proxy_hint() {
        let out: Value =
            serde_json::from_str(&verify_key(&cfg("https://cloud.example", KEY))).unwrap();
        assert_eq!(out["code"], "CLOUD_UNAVAILABLE");
        let message = out["message"].as_str().unwrap();
        assert!(message.contains("https is not supported"), "{message}");
        assert!(message.contains("proxy"), "{message}");
    }

    #[test]
    fn the_key_never_appears_in_any_payload() {
        let seen = Seen::default();
        let url = serve(
            Some(http(401, r#"{"code":"UNAUTHORIZED","message":"bad key"}"#)),
            seen,
        );
        let config = cfg(&url, KEY);
        for payload in [
            verify_key(&config),
            search_skills(&config, &args(json!({"query": "x"}))),
            fetch_skill_detail(&config, &args(json!({"cloud_skill_id": "cs_1"}))),
        ] {
            assert!(!payload.contains(KEY), "{payload}");
        }
    }

    #[test]
    fn api_url_joins_the_version_prefix() {
        assert_eq!(
            api_url("https://cloud.example/", "/skills/search"),
            "https://cloud.example/api/v2/skills/search"
        );
        assert_eq!(
            api_url("http://127.0.0.1:8080", "smoke"),
            "http://127.0.0.1:8080/api/v2/smoke"
        );
    }
}
