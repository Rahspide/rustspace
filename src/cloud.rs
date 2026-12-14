//! Cloud API reads over HTTP or HTTPS, against the address the operator set.
//!
//! The wire protocol is the OpenSpace cloud API v2 — a compatibility target
//! taken from `openspace/cloud/client.py` + `base.py` + `transport.py`, not a
//! service this build points at. The base URL is `RUSTSPACE_CLOUD_URL`, and
//! the paths are `smoke()` (`GET /api/v2/smoke`), `recall()` (`POST
//! /api/v2/recall/search`), `pull_projection()` (`POST /api/v2/packages/pull`),
//! `search_skills()` (`POST /api/v2/skills/search`), `fetch_cloud_skill()`
//! (`GET /api/v2/skills/{id}`).
//! `X-API-Key` carries the credential only when one is configured; error
//! bodies keep the server's own shape (`code|error_code|error|type`,
//! `message|detail`, `retryable`, `field_errors`, `suggested_action`,
//! `request_id`).
//!
//! Bundles go the other way: `import_skill` / `import_package_bundle` fetch a
//! zip (`GET /skills/{id}/bundle`, `GET /packages/{id}/bundle`) and extract it
//! under `target_dir`, and `upload_skill` posts a skill directory to `POST
//! /skills/upload` as multipart, after the local trust gate and the secret
//! scan. Extraction refuses absolute paths, `..` components and symlink
//! entries, checks each file's CRC-32 and uncompressed size, and is bounded in
//! count and size.
//!
//! The package tree reads only: `package_root()` (`GET /packages/root`),
//! `package_children()` (`GET /packages/{id}/children`), `domain_index()`
//! (`GET /packages/domain-index`) and `subtree_for_upload()` (`GET
//! /packages/{id}/subtree-for-upload`).
//!
//! Telemetry is `telemetry()`: `POST /telemetry/{event}` for the five event
//! stems the original accepts (`action-step-reported`, `task-reported`,
//! `skill-use-reported`, `evolve-reported`, `usage-reported`), body forwarded
//! as it was given. The auto-send behind `RUSTSPACE_CLOUD_TELEMETRY` uses the
//! same call; a failure there is logged, never raised.
//!
//! Account and agent-key calls follow `openspace/cloud/account.py`: the three
//! sign-in endpoints are v2 and carry no credential at all —
//! `auth_register()` (`POST /api/v2/auth/users/register`), `auth_login()`
//! (`POST /api/v2/auth/users/login`) and `agent_bootstrap()` (`POST
//! /api/v2/auth/agent-bootstrap`, whose one-time `api_key` is the answer) —
//! while the agent helpers are v1 with a user bearer token: `agents_list()`
//! (`GET /agents`), `agent_create()` (`POST /agents`), `agent_rotate_key()`
//! (`POST /agents/{id}/rotate-key`) and `auth_me()` (`GET /auth/me`, bearer or
//! `X-API-Key`).
//!
//! Not ported: the task-trace artifact upload (multipart
//! `POST /telemetry/task-trace-artifacts`) and the flow-level orchestration
//! around these calls (register-or-reuse, key persistence, post-bootstrap
//! verification, the telemetry outbox) — each action here is one request. A
//! password
//! never leaves in a request body it does not belong in and is scrubbed from an
//! error body; the key is never logged and never echoed. The local-to-cloud
//! mapping store is kept in the legacy `openspace.db` (`skill_cloud_bindings`,
//! the original client's schema), written on import and read when a `fix` or
//! `derive` upload resolves `parent_local_skill_ids`.

use crate::config::{CloudMode, Config};
use crate::index::{HttpError, HttpRequest, HttpResponse, http_request};
use rmcp::model::JsonObject;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Same bound as the original client's JSON calls.
pub(crate) const CLOUD_TIMEOUT: Duration = Duration::from_secs(30);
/// `pull_packages` uses 60 s on the original client.
const PULL_TIMEOUT: Duration = Duration::from_secs(60);
/// `download_skill_bundle` / `download_package_bundle` / upload bounds.
const SKILL_BUNDLE_TIMEOUT: Duration = Duration::from_secs(120);
const PACKAGE_BUNDLE_TIMEOUT: Duration = Duration::from_secs(180);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(180);
/// `V2_RECALL_SEARCH_MAX_LIMIT`.
pub(crate) const SEARCH_MAX_LIMIT: i64 = 50;
const USER_AGENT: &str = "RustSpace-Client/0.1";

/// How much a bundle may bring in. Far above a real skill, small enough that a
/// hostile zip is refused while it is still cheap to refuse.
const MAX_BUNDLE_ZIP_BYTES: usize = 64 * 1024 * 1024;
const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;

/// The most bytes of any cloud answer this client will read, JSON or bundle:
/// read bounded, so a server that streams forever is refused instead of
/// buffered. One megabyte of headroom over the bundle ceiling covers the
/// headers on top of a legal zip.
const MAX_RESPONSE_BYTES: usize = MAX_BUNDLE_ZIP_BYTES + 1024 * 1024;

#[derive(Clone, Copy)]
struct Limits {
    files: usize,
    file_bytes: usize,
    total_bytes: usize,
}

const BUNDLE_LIMITS: Limits = Limits {
    files: 2_000,
    file_bytes: 32 * 1024 * 1024,
    total_bytes: 64 * 1024 * 1024,
};

/// `{base}/api/{version}{path}`, base trimmed of trailing slashes.
fn versioned_url(base: &str, version: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    format!("{base}/api/{version}{path}")
}

/// What a call presents as proof. `Configured` is the reads' `X-API-Key` from
/// the settings; the sign-in endpoints take none at all, not even that one.
#[derive(Clone, Copy)]
enum Credential<'a> {
    Configured,
    None,
    Bearer(&'a str),
    ApiKey(&'a str),
}

/// A failed call: the HTTP status (0 when nothing answered) and the payload.
struct Failure {
    status: u16,
    payload: String,
}

/// One outbound request. The reads ask for JSON, a bundle asks for zip bytes,
/// an upload carries a multipart body; everything else is the same.
struct Request<'a> {
    method: &'a str,
    path: &'a str,
    accept: &'a str,
    content_type: Option<&'a str>,
    body: Option<&'a [u8]>,
    timeout: Duration,
}

fn send(cfg: &Config, request: Request<'_>) -> Result<HttpResponse, Failure> {
    send_with(cfg, request, "v2", Credential::Configured)
}

/// `send` with the API version and the credential picked per call.
fn send_with(
    cfg: &Config,
    request: Request<'_>,
    version: &str,
    credential: Credential<'_>,
) -> Result<HttpResponse, Failure> {
    let url = versioned_url(&cfg.cloud_url, version, request.path);
    let mut headers = vec![
        ("User-Agent".to_string(), USER_AGENT.to_string()),
        ("Accept".to_string(), request.accept.to_string()),
    ];
    match credential {
        // Optional: a server the operator runs may ask for no key at all.
        Credential::Configured if !cfg.cloud_api_key.is_empty() => {
            headers.push(("X-API-Key".to_string(), cfg.cloud_api_key.clone()));
        }
        Credential::Bearer(token) => {
            headers.push(("Authorization".to_string(), format!("Bearer {token}")));
        }
        Credential::ApiKey(key) => headers.push(("X-API-Key".to_string(), key.to_string())),
        Credential::Configured | Credential::None => {}
    }
    if let Some(content_type) = request.content_type {
        headers.push(("Content-Type".to_string(), content_type.to_string()));
    }
    let response = http_request(&HttpRequest {
        method: request.method,
        url: &url,
        headers,
        body: request.body,
        timeout: request.timeout,
        max_body: MAX_RESPONSE_BYTES,
    })
    .map_err(|e| Failure {
        status: 0,
        payload: match e {
            HttpError::TooLarge(limit) => failure(
                "CLOUD_RESPONSE_TOO_LARGE",
                format!("the cloud answer is over the {limit} byte limit; nothing was written"),
            ),
            e => local_error(&e.to_string()),
        },
    })?;
    if !(200..300).contains(&response.status) {
        return Err(Failure {
            status: response.status,
            payload: error_payload(&response),
        });
    }
    Ok(response)
}

fn call(
    cfg: &Config,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<HttpResponse, Failure> {
    let payload = body.map(|v| v.to_string());
    send(
        cfg,
        Request {
            method,
            path,
            accept: "application/json",
            content_type: payload.is_some().then_some("application/json"),
            body: payload.as_deref().map(str::as_bytes),
            timeout: CLOUD_TIMEOUT,
        },
    )
}

/// A local refusal that is not a wire problem: a bad argument, a missing trust
/// record, a hostile bundle. Not retryable, and it names its own code.
fn failure(code: &str, message: impl Into<String>) -> String {
    json!({
        "status": "error",
        "code": code,
        "message": message.into(),
        "retryable": false,
    })
    .to_string()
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

/// A bad argument, refused locally before any request goes out.
fn invalid_argument(message: impl Into<String>) -> String {
    failure("CLOUD_INVALID_ARGUMENT", message)
}

/// `POST /recall/search`: telemetry-covered package search (`search_packages`).
/// `limit` is validated against 1..=50 rather than clamped, so a caller learns
/// its bound was wrong instead of silently getting fewer results.
pub(crate) fn recall(cfg: &Config, args: &JsonObject) -> String {
    let Some(query) = text_arg(args, "query") else {
        return invalid_argument("query is required for action recall");
    };
    let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(10);
    if !(1..=SEARCH_MAX_LIMIT).contains(&limit) {
        return invalid_argument(format!(
            "limit must be between 1 and {SEARCH_MAX_LIMIT}, got {limit}"
        ));
    }
    let audience = text_arg(args, "audience").unwrap_or("requester_visible");
    let mut body = json!({
        "request_id": format!("recall-{}", random_hex()),
        "query": query,
        "audience": audience,
        "limit": limit,
    });
    if let Some(task_id) = text_arg(args, "task_id") {
        body["task_id"] = json!(task_id);
    }
    match call(cfg, "POST", "/recall/search", Some(&body)) {
        Ok(response) => json_or_error(&response),
        Err(failure) => failure.payload,
    }
}

/// `POST /packages/pull`: telemetry-covered package selection
/// (`pull_packages`). `search_id` comes from a prior `recall`; `package_ids`
/// is the chosen subset (1..=50). The request id keeps the original client's
/// `package-pull-` prefix.
pub(crate) fn pull_projection(cfg: &Config, args: &JsonObject) -> String {
    let Some(search_id) = text_arg(args, "search_id") else {
        return invalid_argument("search_id is required for action pull_projection");
    };
    let Some(raw_ids) = args.get("package_ids").and_then(Value::as_array) else {
        return invalid_argument("package_ids is required for action pull_projection");
    };
    let mut package_ids = Vec::with_capacity(raw_ids.len());
    for raw in raw_ids {
        match raw.as_str().map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => package_ids.push(id.to_string()),
            None => {
                return invalid_argument(
                    "package_ids must be non-empty strings and none may be blank",
                );
            }
        }
    }
    if package_ids.is_empty() || package_ids.len() > SEARCH_MAX_LIMIT as usize {
        return invalid_argument(format!(
            "package_ids must hold between 1 and {SEARCH_MAX_LIMIT} ids, got {}",
            package_ids.len()
        ));
    }
    let audience = text_arg(args, "audience").unwrap_or("requester_visible");
    let body = json!({
        "request_id": format!("package-pull-{}", random_hex()),
        "search_id": search_id,
        "package_ids": package_ids,
        "audience": audience,
    });
    let payload = body.to_string();
    match send(
        cfg,
        Request {
            method: "POST",
            path: "/packages/pull",
            accept: "application/json",
            content_type: Some("application/json"),
            body: Some(payload.as_bytes()),
            timeout: PULL_TIMEOUT,
        },
    ) {
        Ok(response) => json_or_error(&response),
        Err(failure) => failure.payload,
    }
}

// ------------------------------------------------------------ package tree

/// The client's own default for both children pages.
const PAGE_DEFAULT_LIMIT: i64 = 50;
/// The original client sets no ceiling; a page is bounded here so one call
/// cannot ask the server for everything. 200 is four default pages.
const PAGE_MAX_LIMIT: i64 = 200;

/// `GET` with a query built the way `_encode_query` builds it: absent values
/// are dropped, the rest are percent-encoded and joined with `&`.
fn get_json(cfg: &Config, path: &str, query: &[(&str, String)]) -> String {
    let query = query
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let path = if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    };
    match call(cfg, "GET", &path, None) {
        Ok(response) => json_or_error(&response),
        Err(failure) => failure.payload,
    }
}

/// `get_packages_root`: `GET /packages/root`, the entry point of the tree,
/// returned as it arrives.
pub(crate) fn package_root(cfg: &Config) -> String {
    get_json(cfg, "/packages/root", &[])
}

/// `get_package_domain_index`: `GET /packages/domain-index`, every domain and
/// sub-domain node with the `snapshot_version` an upload placement needs.
pub(crate) fn domain_index(cfg: &Config) -> String {
    get_json(cfg, "/packages/domain-index", &[])
}

/// `get_package_children`: `GET /packages/{id}/children`, one page of child
/// packages and one page of skills. The two paginations are independent, so
/// each keeps its own cursor and limit; both limits default to 50.
pub(crate) fn package_children(cfg: &Config, args: &JsonObject) -> String {
    let Some(id) = text_arg(args, "package_id") else {
        return invalid_argument("package_id is required for action package_children");
    };
    let audience = text_arg(args, "audience").unwrap_or("requester_visible");
    let mut limits = [PAGE_DEFAULT_LIMIT; 2];
    for (limit, name) in limits
        .iter_mut()
        .zip(["child_packages_limit", "skills_limit"])
    {
        let wanted = args
            .get(name)
            .and_then(Value::as_i64)
            .unwrap_or(PAGE_DEFAULT_LIMIT);
        if !(1..=PAGE_MAX_LIMIT).contains(&wanted) {
            return invalid_argument(format!(
                "{name} must be between 1 and {PAGE_MAX_LIMIT}, got {wanted}"
            ));
        }
        *limit = wanted;
    }
    let path = format!("/packages/{}/children", percent_encode(id));
    get_json(
        cfg,
        &path,
        &[
            ("audience", audience.to_string()),
            (
                "child_packages_cursor",
                text_arg(args, "child_packages_cursor")
                    .unwrap_or("")
                    .to_string(),
            ),
            ("child_packages_limit", limits[0].to_string()),
            (
                "skills_cursor",
                text_arg(args, "skills_cursor").unwrap_or("").to_string(),
            ),
            ("skills_limit", limits[1].to_string()),
        ],
    )
}

/// `get_package_subtree_for_upload`: `GET /packages/{id}/subtree-for-upload`,
/// the server-side placement read an upload leans on. `snapshot_version` is
/// optional and, like every query value here, dropped when absent.
pub(crate) fn subtree_for_upload(cfg: &Config, args: &JsonObject) -> String {
    let Some(id) = text_arg(args, "package_id") else {
        return invalid_argument("package_id is required for action subtree_for_upload");
    };
    let path = format!("/packages/{}/subtree-for-upload", percent_encode(id));
    get_json(
        cfg,
        &path,
        &[(
            "snapshot_version",
            text_arg(args, "snapshot_version").unwrap_or("").to_string(),
        )],
    )
}

// ---------------------------------------------------------------- telemetry

/// The five event stems `report_telemetry` accepts, in the original's order.
pub(crate) const TELEMETRY_EVENTS: [&str; 5] = [
    "action-step-reported",
    "task-reported",
    "skill-use-reported",
    "evolve-reported",
    "usage-reported",
];

/// `report_telemetry`: `POST /telemetry/{event}` with the body forwarded as the
/// caller built it — this build neither adds a field nor drops one. An event
/// outside the five is refused before a path is built, which is the original's
/// own check; `Err` is a ready payload for the caller to decide about.
pub(crate) fn telemetry(cfg: &Config, event: &str, body: &Value) -> Result<String, String> {
    let Some(event) = TELEMETRY_EVENTS.iter().find(|known| **known == event) else {
        return Err(failure(
            "CLOUD_INVALID_ARGUMENT",
            format!(
                "unsupported telemetry event '{event}'; expected one of [{}]",
                TELEMETRY_EVENTS.join(", ")
            ),
        ));
    };
    let path = format!("/telemetry/{event}");
    match call(cfg, "POST", &path, Some(body)) {
        Ok(response) => Ok(json_or_error(&response)),
        Err(failed) => Err(failed.payload),
    }
}

/// `utc_now_iso()` as the original writes it: RFC 3339, UTC, `Z`-suffixed.
pub(crate) fn occurred_at_now() -> String {
    format!("{}Z", crate::store::stamp_iso())
}

/// `short_cloud_request_id`: derived from the event and the body, so a retry of
/// the same report carries the same id and the server can dedupe it.
pub(crate) fn telemetry_request_id(event: &str, body: &Value) -> String {
    let digest = crate::store::sha256_hex(&body.to_string());
    format!("rustspace:{event}:{}", &digest[..16])
}

/// The two fields every original payload opens with, added only when the
/// caller left them out: a caller that names its own keeps it.
pub(crate) fn with_telemetry_defaults(event: &str, body: &mut JsonObject) {
    if !body.contains_key("request_id") {
        let request_id = telemetry_request_id(event, &Value::Object(body.clone()));
        body.insert("request_id".into(), json!(request_id));
    }
    if !body.contains_key("occurred_at") {
        body.insert("occurred_at".into(), json!(occurred_at_now()));
    }
}

/// The `cloud_telemetry` action: one event, the body as the caller built it.
/// `task_id` and `status` are folded in when given at the top level;
/// `request_id`/`occurred_at` are added when neither the body nor the caller
/// sets them.
pub(crate) fn telemetry_action(cfg: &Config, args: &JsonObject) -> String {
    let Some(event) = text_arg(args, "event") else {
        return invalid_argument("event is required for action cloud_telemetry");
    };
    let Some(mut body) = args.get("payload").and_then(Value::as_object).cloned() else {
        return invalid_argument(
            "payload is required for action cloud_telemetry and must be an object",
        );
    };
    for name in ["task_id", "status"] {
        if let Some(value) = text_arg(args, name) {
            body.entry(name).or_insert_with(|| json!(value));
        }
    }
    with_telemetry_defaults(event, &mut body);
    match telemetry(cfg, event, &Value::Object(body)) {
        Ok(answer) => answer,
        Err(payload) => payload,
    }
}

/// The flag-gated auto-send behind `RUSTSPACE_CLOUD_TELEMETRY=on`: one event
/// and one request, and a failure that stays a debug line so the caller's own
/// answer is untouched. No content field is ever put in the body.
pub fn auto_report(cfg: &Config, event: &str, body: Value) {
    if !cfg.cloud_telemetry || !configured(cfg) {
        return;
    }
    let mut body = body.as_object().cloned().unwrap_or_default();
    with_telemetry_defaults(event, &mut body);
    if let Err(payload) = telemetry(cfg, event, &Value::Object(body)) {
        tracing::debug!(event, "telemetry not sent: {payload}");
    }
}

/// `live` plus an address: the only state in which a cloud call is attempted.
/// A key is optional, so a server that needs none works without one.
pub(crate) fn configured(cfg: &Config) -> bool {
    cfg.cloud_mode == CloudMode::Live && !cfg.cloud_url.is_empty()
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

fn text_arg<'a>(args: &'a JsonObject, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

// ------------------------------------------------- account and agent keys

/// `_require_email_password`: the email trimmed and non-empty, the password
/// kept byte for byte (trimming would change what is signed in with) and
/// bounded 8..=72 like the original.
fn email_password(args: &JsonObject) -> Result<(String, String), String> {
    let email = text_arg(args, "email").ok_or("email is required")?;
    let password = args
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !(8..=72).contains(&password.chars().count()) {
        return Err("password must be 8 to 72 characters".into());
    }
    Ok((email.to_string(), password.to_string()))
}

/// The v1 agent calls take a user bearer token, never the agent key.
fn user_token(args: &JsonObject) -> Result<&str, String> {
    text_arg(args, "access_token").ok_or_else(|| {
        "access_token is required: run action login_user and pass the access_token it returned"
            .into()
    })
}

/// One account call: the version, the credential, and a JSON body when there is
/// one.
fn account_call(
    cfg: &Config,
    version: &str,
    credential: Credential<'_>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<HttpResponse, Failure> {
    let payload = body.map(|v| v.to_string());
    send_with(
        cfg,
        Request {
            method,
            path,
            accept: "application/json",
            content_type: payload.is_some().then_some("application/json"),
            body: payload.as_deref().map(str::as_bytes),
            timeout: CLOUD_TIMEOUT,
        },
        version,
        credential,
    )
}

/// The server's answer as it came, except that the account password is
/// scrubbed out of it, success or failure: a server that echoes it back still
/// does not get it into a payload.
fn answered(result: Result<HttpResponse, Failure>, password: &str) -> String {
    let body = match result {
        Ok(response) => json_or_error(&response),
        Err(failure) => failure.payload,
    };
    if password.is_empty() {
        body
    } else {
        body.replace(password, "<redacted>")
    }
}

/// `register_user`: `POST /api/v2/auth/users/register`, answering the created
/// user. The original accepts a `name` argument and does not send it; the body
/// is the email and the password.
pub(crate) fn auth_register(cfg: &Config, args: &JsonObject) -> String {
    let (email, password) = match email_password(args) {
        Ok(pair) => pair,
        Err(message) => return invalid_argument(message),
    };
    let body = json!({"email": email.as_str(), "password": password.as_str()});
    answered(
        account_call(
            cfg,
            "v2",
            Credential::None,
            "POST",
            "/auth/users/register",
            Some(&body),
        ),
        &password,
    )
}

/// `login_user`: `POST /api/v2/auth/users/login`, answering the token pair and
/// the user. `access_token` from here is what the v1 agent calls need.
pub(crate) fn auth_login(cfg: &Config, args: &JsonObject) -> String {
    let (email, password) = match email_password(args) {
        Ok(pair) => pair,
        Err(message) => return invalid_argument(message),
    };
    let body = json!({"email": email.as_str(), "password": password.as_str()});
    answered(
        account_call(
            cfg,
            "v2",
            Credential::None,
            "POST",
            "/auth/users/login",
            Some(&body),
        ),
        &password,
    )
}

/// `agent_bootstrap`: `POST /api/v2/auth/agent-bootstrap`, no credential at all
/// — no `Authorization`, no `X-API-Key`, not even the configured key, by the
/// original's contract. The `api_key` in the answer is the only copy: the
/// server shows it once, and this build stores nothing.
pub(crate) fn agent_bootstrap(cfg: &Config, args: &JsonObject) -> String {
    let (email, password) = match email_password(args) {
        Ok(pair) => pair,
        Err(message) => return invalid_argument(message),
    };
    let agent_name = match args.get("agent_name").and_then(Value::as_str) {
        Some(name) if name.trim().is_empty() => {
            return invalid_argument("agent_name is required");
        }
        Some(name) => name.trim().to_string(),
        // The original's default argument, which the settings also carry.
        None => cfg.cloud_agent_name.clone(),
    };
    let body = json!({
        "email": email.as_str(),
        "password": password.as_str(),
        "agent_name": agent_name.as_str(),
    });
    answered(
        account_call(
            cfg,
            "v2",
            Credential::None,
            "POST",
            "/auth/agent-bootstrap",
            Some(&body),
        ),
        &password,
    )
}

/// `list_agents`: `GET /api/v1/agents` with the user bearer token; the answer
/// is the owner's agent array.
pub(crate) fn agents_list(cfg: &Config, args: &JsonObject) -> String {
    let token = match user_token(args) {
        Ok(token) => token,
        Err(message) => return invalid_argument(message),
    };
    answered(
        account_call(cfg, "v1", Credential::Bearer(token), "GET", "/agents", None),
        "",
    )
}

/// `create_agent`: `POST /api/v1/agents`, answering a second one-time
/// `api_key`.
pub(crate) fn agent_create(cfg: &Config, args: &JsonObject) -> String {
    let token = match user_token(args) {
        Ok(token) => token,
        Err(message) => return invalid_argument(message),
    };
    let Some(name) = text_arg(args, "name") else {
        return invalid_argument("name is required for action create_agent");
    };
    let body = json!({"name": name});
    answered(
        account_call(
            cfg,
            "v1",
            Credential::Bearer(token),
            "POST",
            "/agents",
            Some(&body),
        ),
        "",
    )
}

/// `rotate_agent_key`: `POST /api/v1/agents/{id}/rotate-key`, answering the new
/// one-time `api_key` and retiring the old one.
pub(crate) fn agent_rotate_key(cfg: &Config, args: &JsonObject) -> String {
    let token = match user_token(args) {
        Ok(token) => token,
        Err(message) => return invalid_argument(message),
    };
    let Some(id) = text_arg(args, "agent_id") else {
        return invalid_argument("agent_id is required for action rotate_agent_key");
    };
    let path = format!("/agents/{}/rotate-key", percent_encode(id));
    answered(
        account_call(cfg, "v1", Credential::Bearer(token), "POST", &path, None),
        "",
    )
}

/// `me`: `GET /api/v1/auth/me`, with exactly one of a user bearer token or an
/// agent key — the original refuses both and neither.
pub(crate) fn auth_me(cfg: &Config, args: &JsonObject) -> String {
    let credential = match (text_arg(args, "access_token"), text_arg(args, "api_key")) {
        (Some(token), None) => Credential::Bearer(token),
        (None, Some(key)) => Credential::ApiKey(key),
        _ => return invalid_argument("provide exactly one of access_token or api_key"),
    };
    answered(
        account_call(cfg, "v1", credential, "GET", "/auth/me", None),
        "",
    )
}

// ---------------------------------------------------------------- bundles

#[derive(Clone, Copy, PartialEq)]
enum Bundle {
    Skill,
    Package,
}

/// `import_skill`: `GET /skills/{cloud_skill_id}/bundle`, unzipped into
/// `target_dir` (default: `imports/` beside the index database).
pub(crate) fn import_skill(cfg: &Config, args: &JsonObject) -> String {
    import_bundle(cfg, args, Bundle::Skill)
}

/// `import_package_bundle`: the same for a whole package subtree.
pub(crate) fn import_package_bundle(cfg: &Config, args: &JsonObject) -> String {
    import_bundle(cfg, args, Bundle::Package)
}

fn import_bundle(cfg: &Config, args: &JsonObject, bundle: Bundle) -> String {
    let (action, id_arg, kind, timeout) = match bundle {
        Bundle::Skill => (
            "import_skill",
            "cloud_skill_id",
            "skills",
            SKILL_BUNDLE_TIMEOUT,
        ),
        Bundle::Package => (
            "import_package_bundle",
            "cloud_package_id",
            "packages",
            PACKAGE_BUNDLE_TIMEOUT,
        ),
    };
    let Some(id) = text_arg(args, id_arg) else {
        return local_error(&format!("{id_arg} is required for action {action}"));
    };
    let audience = text_arg(args, "audience").unwrap_or("requester_visible");
    let path = format!(
        "/{kind}/{}/bundle?audience={}",
        percent_encode(id),
        percent_encode(audience)
    );
    let response = match send(
        cfg,
        Request {
            method: "GET",
            path: &path,
            accept: "application/zip, application/octet-stream",
            content_type: None,
            body: None,
            timeout,
        },
    ) {
        Ok(response) => response,
        Err(failure) => return failure.payload,
    };
    if response.body.len() > MAX_BUNDLE_ZIP_BYTES {
        return failure(
            "CLOUD_BUNDLE_TOO_LARGE",
            format!(
                "the bundle is {} bytes, over the {MAX_BUNDLE_ZIP_BYTES} byte limit; nothing was written",
                response.body.len()
            ),
        );
    }
    let (target, defaulted) = match text_arg(args, "target_dir") {
        Some(dir) => (PathBuf::from(dir), false),
        None => (
            cfg.index_db
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join("imports"),
            true,
        ),
    };
    if let Err(e) = std::fs::create_dir_all(&target) {
        return failure(
            "CLOUD_IMPORT_TARGET",
            format!("cannot create {}: {e}", target.display()),
        );
    }
    let files = match extract_zip(&response.body, &target, BUNDLE_LIMITS) {
        Ok(files) => files,
        Err(payload) => return payload,
    };
    let bound = bind_imported(cfg, &target, bundle, id);
    let mut out = json!({
        "status": "success",
        "action": action,
        "api_version": "v2",
        "audience": audience,
        "target_dir": target.display().to_string(),
        "target_dir_defaulted": defaulted,
        "bundle_bytes": response.body.len(),
        "file_count": files.len(),
        "files": files,
        "local_skills": bound,
        "next": "run `rustspace index` so the imported skills reach the search index",
    });
    if bundle == Bundle::Skill {
        out["cloud_skill_id"] = json!(id);
    } else {
        out["cloud_package_id"] = json!(id);
    }
    out.to_string()
}

/// The skills a bundle brought in as `(cloud_skill_id, directory)`. A skill
/// bundle is one skill; a package bundle carries them under `skills/`, each
/// directory named after its cloud id — the layout the original client binds.
fn imported_skills(target: &Path, bundle: Bundle, requested_id: &str) -> Vec<(String, PathBuf)> {
    let has_skill_md = |dir: &Path| dir.join("SKILL.md").is_file();
    let mut dirs: Vec<PathBuf> = match bundle {
        Bundle::Skill => {
            if has_skill_md(target) {
                vec![target.to_path_buf()]
            } else {
                Vec::new()
            }
        }
        Bundle::Package => std::fs::read_dir(target.join("skills"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_dir() && has_skill_md(path))
                    .collect()
            })
            .unwrap_or_default(),
    };
    dirs.sort();
    dirs.into_iter()
        .filter_map(|dir| {
            let name = dir.file_name()?.to_string_lossy().into_owned();
            let cloud_id = match bundle {
                Bundle::Skill => requested_id.to_string(),
                Bundle::Package => name,
            };
            Some((cloud_id, dir))
        })
        .collect()
}

/// Write one mapping row per imported skill, so a later `fix`/`derive` upload
/// can resolve `parent_local_skill_ids`. A missing store is not an error: the
/// import already happened.
fn bind_imported(cfg: &Config, target: &Path, bundle: Bundle, requested_id: &str) -> Vec<Value> {
    let Some(store) = cfg.legacy_store.as_deref().filter(|path| path.is_file()) else {
        return Vec::new();
    };
    let pulled = format!("{}Z", crate::store::stamp_iso());
    let package_path = (bundle == Bundle::Package).then_some(requested_id);
    imported_skills(target, bundle, requested_id)
        .into_iter()
        .filter_map(|(cloud_id, dir)| {
            // A re-import keeps the local id it already had.
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            let local_id = crate::store::local_id_for_cloud(store, &cloud_id)
                .unwrap_or_else(|| format!("{name}__imp_{}", crate::store::uuid8(&cloud_id)));
            let local_path = std::fs::canonicalize(&dir)
                .unwrap_or(dir)
                .display()
                .to_string();
            let binding = crate::store::CloudBinding {
                local_skill_id: &local_id,
                cloud_skill_id: &cloud_id,
                local_path: &local_path,
                package_path,
            };
            crate::store::record_cloud_binding(store, &binding).then(|| {
                json!({
                    "local_skill_id": local_id,
                    "cloud_skill_id": cloud_id,
                    "local_path": local_path,
                    "sync_state": "clean",
                    "last_pulled_at": pulled,
                })
            })
        })
        .collect()
}

// ------------------------------------------------------------------- zip

const ZIP_EOCD: u32 = 0x0605_4b50;
const ZIP_CENTRAL: u32 = 0x0201_4b50;
const ZIP_LOCAL: u32 = 0x0403_4b50;

struct ZipEntry {
    name: String,
    is_dir: bool,
    is_symlink: bool,
    method: u16,
    compressed: usize,
    crc: u32,
    uncompressed: usize,
    data_start: usize,
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn bad_zip(message: impl Into<String>) -> String {
    failure("CLOUD_BUNDLE_INVALID", message)
}

/// The CRC-32 (IEEE) table, built at compile time so no crate is pulled in for
/// one 256-entry lookup table.
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// CRC-32 (IEEE), the checksum a zip stores per entry.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = CRC32_TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// Central directory → local header → offset of the entry's bytes. A minimal
/// reader on purpose: the crate adds `flate2` for the deflate stream and
/// nothing else, and the checks this tool needs (names, sizes, symlinks) are
/// cheaper to own than to configure around.
fn zip_entries(data: &[u8]) -> Result<Vec<ZipEntry>, String> {
    let eocd = (data.len().saturating_sub(22 + 65_535)..=data.len().saturating_sub(22))
        .rev()
        .find(|&i| u32_at(data, i) == Some(ZIP_EOCD))
        .ok_or_else(|| bad_zip("the bundle is not a valid zip file"))?;
    let count = u16_at(data, eocd + 10).unwrap_or(0) as usize;
    let mut offset = u32_at(data, eocd + 16).unwrap_or(0) as usize;
    let mut entries = Vec::new();
    for _ in 0..count {
        if u32_at(data, offset) != Some(ZIP_CENTRAL) {
            return Err(bad_zip("the bundle's central directory is corrupt"));
        }
        let flags = u16_at(data, offset + 8).unwrap_or(0);
        let method = u16_at(data, offset + 10).unwrap_or(u16::MAX);
        let crc = u32_at(data, offset + 16).unwrap_or(0);
        let compressed = u32_at(data, offset + 20).unwrap_or(0) as usize;
        let uncompressed = u32_at(data, offset + 24).unwrap_or(0) as usize;
        let name_len = u16_at(data, offset + 28).unwrap_or(0) as usize;
        let extra_len = u16_at(data, offset + 30).unwrap_or(0) as usize;
        let comment_len = u16_at(data, offset + 32).unwrap_or(0) as usize;
        // High word is the Unix mode when the entry was made on Unix.
        let mode = u32_at(data, offset + 38).unwrap_or(0) >> 16;
        let local = u32_at(data, offset + 42).unwrap_or(0) as usize;
        let name_start = offset + 46;
        let name = data
            .get(name_start..name_start + name_len)
            .and_then(|raw| std::str::from_utf8(raw).ok())
            .ok_or_else(|| bad_zip("the bundle holds an entry name that is not UTF-8"))?
            .to_string();
        if flags & 1 != 0 {
            return Err(bad_zip("the bundle is encrypted and cannot be read"));
        }
        if u32_at(data, local) != Some(ZIP_LOCAL) {
            return Err(bad_zip(format!(
                "the bundle's local header for {name} is corrupt"
            )));
        }
        let data_start = local
            + 30
            + u16_at(data, local + 26).unwrap_or(0) as usize
            + u16_at(data, local + 28).unwrap_or(0) as usize;
        if data_start + compressed > data.len() {
            return Err(bad_zip(format!(
                "the bundle's entry {name} runs past the end"
            )));
        }
        entries.push(ZipEntry {
            is_dir: name.ends_with('/'),
            is_symlink: mode & 0o170_000 == 0o120_000,
            name,
            method,
            compressed,
            crc,
            uncompressed,
            data_start,
        });
        offset = name_start + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

/// Refuse anything that could land outside the target: absolute names, `..`,
/// backslashes (a separator on Windows), control characters, empty components.
fn safe_relative(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.len() > 4096 || name.contains('\\') {
        return None;
    }
    if name.chars().any(|c| c.is_control() || c == ':') {
        return None;
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed.is_empty() {
        return None;
    }
    let mut path = PathBuf::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.len() > 255 {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

fn unsafe_entry(name: &str) -> String {
    failure(
        "CLOUD_BUNDLE_UNSAFE_PATH",
        format!("the bundle holds an unsafe path ({name:?}); nothing was written"),
    )
}

fn entry_bytes(data: &[u8], entry: &ZipEntry, limit: usize) -> Result<Vec<u8>, String> {
    let raw = data
        .get(entry.data_start..entry.data_start + entry.compressed)
        .ok_or_else(|| bad_zip(format!("{} runs past the end of the bundle", entry.name)))?;
    if raw.len() > limit {
        return Err(failure(
            "CLOUD_BUNDLE_TOO_LARGE",
            format!("{} is over the {limit} byte per-file limit", entry.name),
        ));
    }
    let mut out = Vec::new();
    match entry.method {
        0 => out.extend_from_slice(raw),
        8 => {
            // Read in bounded chunks: the CRC is computed as bytes arrive, so
            // the whole archive is never materialised at once.
            let mut decoder = flate2::read::DeflateDecoder::new(raw);
            let mut chunk = [0u8; 32 * 1024];
            loop {
                let read = decoder
                    .read(&mut chunk)
                    .map_err(|e| bad_zip(format!("cannot decompress {}: {e}", entry.name)))?;
                if read == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..read]);
                if out.len() > limit {
                    return Err(failure(
                        "CLOUD_BUNDLE_TOO_LARGE",
                        format!("{} is over the {limit} byte per-file limit", entry.name),
                    ));
                }
            }
        }
        other => {
            return Err(bad_zip(format!(
                "{} uses unsupported compression method {other}",
                entry.name
            )));
        }
    }
    if out.len() != entry.uncompressed {
        return Err(failure(
            "CLOUD_BUNDLE_SIZE_MISMATCH",
            format!(
                "{} expands to {} bytes but the bundle says {}",
                entry.name,
                out.len(),
                entry.uncompressed
            ),
        ));
    }
    let actual = crc32(&out);
    if actual != entry.crc {
        return Err(failure(
            "CLOUD_BUNDLE_CRC",
            format!(
                "{} failed its CRC check: the bundle says {:08x}, the bytes give {:08x}",
                entry.name, entry.crc, actual
            ),
        ));
    }
    Ok(out)
}

/// Extract into `root`. Names are all checked before the first byte is
/// written, so a hostile bundle leaves the disk alone instead of half-filled.
fn extract_zip(data: &[u8], root: &Path, limits: Limits) -> Result<Vec<String>, String> {
    let entries = zip_entries(data)?;
    let files: Vec<&ZipEntry> = entries.iter().filter(|entry| !entry.is_dir).collect();
    if files.len() > limits.files {
        return Err(failure(
            "CLOUD_BUNDLE_TOO_LARGE",
            format!(
                "the bundle holds {} files, over the {} file limit",
                files.len(),
                limits.files
            ),
        ));
    }
    let mut relative = Vec::with_capacity(files.len());
    for entry in &files {
        if entry.is_symlink {
            return Err(unsafe_entry(&entry.name));
        }
        let rel = safe_relative(&entry.name).ok_or_else(|| unsafe_entry(&entry.name))?;
        relative.push(rel);
    }
    let mut written = Vec::with_capacity(files.len());
    let mut total = 0usize;
    for (entry, rel) in files.iter().zip(relative) {
        let bytes = entry_bytes(data, entry, limits.file_bytes)?;
        total = total.saturating_add(bytes.len());
        if total > limits.total_bytes {
            return Err(failure(
                "CLOUD_BUNDLE_TOO_LARGE",
                format!(
                    "the bundle expands past the {} byte limit; nothing else was written",
                    limits.total_bytes
                ),
            ));
        }
        let path = root.join(&rel);
        // Names are already component-checked; this is the belt to that brace.
        if !path.starts_with(root) {
            return Err(unsafe_entry(&entry.name));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                failure(
                    "CLOUD_IMPORT_WRITE",
                    format!("cannot create {}: {e}", parent.display()),
                )
            })?;
        }
        std::fs::write(&path, &bytes).map_err(|e| {
            failure(
                "CLOUD_IMPORT_WRITE",
                format!("cannot write {}: {e}", path.display()),
            )
        })?;
        written.push(entry.name.clone());
    }
    if written.is_empty() {
        return Err(failure("CLOUD_BUNDLE_EMPTY", "the bundle holds no files"));
    }
    Ok(written)
}

// ---------------------------------------------------------------- upload

/// Files a skill directory carries for its own bookkeeping, never uploaded.
const SIDECARS: [&str; 3] = [".skill_id", ".cloud_skill.json", ".upload_meta.json"];

/// The same text set the original scans and marks as `text/plain`.
const TEXT_EXTENSIONS: [&str; 19] = [
    ".md", ".txt", ".yaml", ".yml", ".json", ".py", ".sh", ".toml", ".js", ".jsx", ".ts", ".tsx",
    ".html", ".css", ".xml", ".csv", ".ini", ".cfg", ".rst",
];

struct Trust {
    skill_id: String,
}

/// `_record_skill_root`: the store may hold the `SKILL.md` path or the
/// directory itself.
fn record_root(path: &Path) -> PathBuf {
    if path.file_name().is_some_and(|name| name == "SKILL.md") || path.extension().is_some() {
        path.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        path.to_path_buf()
    }
}

fn is_text(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "SKILL.md")
        || path.extension().is_some_and(|ext| {
            TEXT_EXTENSIONS
                .contains(&format!(".{}", ext.to_string_lossy().to_ascii_lowercase()).as_str())
        })
}

/// Either detector the crate already ships: the narrow marker list the
/// evolution gate uses, and the redactor's pattern set (a hit changes the text).
fn has_secret(text: &str) -> bool {
    crate::evolution_authoring::secret(text) || crate::dashboard::redact_text(text) != text
}

fn collect_files(root: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if depth > 32 {
        return Ok(());
    }
    let entries = std::fs::read_dir(root).map_err(|e| {
        failure(
            "SKILL_UPLOAD_READ",
            format!("cannot read {}: {e}", root.display()),
        )
    })?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(link) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if link.is_symlink() {
            continue;
        }
        if link.is_dir() {
            collect_files(&path, depth + 1, out)?;
        } else if path
            .file_name()
            .is_some_and(|name| !SIDECARS.contains(&name.to_string_lossy().as_ref()))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// The local trust gate: `trust_state = trusted` in the legacy store, before
/// any cloud request is made.
fn require_trusted(cfg: &Config, root: &Path) -> Result<Trust, String> {
    let unknown = |message: String| failure("SKILL_TRUST_UNKNOWN", message);
    let Some(store) = cfg.legacy_store.as_deref() else {
        return Err(unknown(
            "skill upload needs a trusted local skill record; no legacy store is configured \
             (RUSTSPACE_LEGACY_STORE)"
                .into(),
        ));
    };
    if !store.is_file() {
        return Err(unknown(format!(
            "skill upload needs a trusted local skill record in {}; the store does not exist",
            store.display()
        )));
    }
    let conn = crate::store::open_ro(store)
        .map_err(|e| unknown(format!("cannot open {}: {e}", store.display())))?;
    let columns: Vec<String> = (|| {
        let mut stmt = conn.prepare("PRAGMA table_info(skill_records)")?;
        let mapped = stmt.query_map([], |row| row.get::<_, String>(1))?;
        Ok::<_, rusqlite::Error>(mapped.filter_map(Result::ok).collect())
    })()
    .map_err(|e| {
        unknown(format!(
            "cannot read skill_records in {}: {e}",
            store.display()
        ))
    })?;
    if columns.is_empty() {
        return Err(unknown(format!(
            "{} holds no skill_records table, so no trusted record can be checked",
            store.display()
        )));
    }
    // An old store without the column predates trust states; the original
    // treats that as trusted, and so does this build.
    let trust = if columns.iter().any(|column| column == "trust_state") {
        "trust_state"
    } else {
        "'trusted'"
    };
    let local_id = std::fs::read_to_string(root.join(".skill_id"))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|id| !id.is_empty());
    let (clause, param) = match &local_id {
        Some(id) => ("skill_id = ?1", id.clone()),
        None => (
            "path LIKE ?1 AND is_active = 1 ORDER BY last_updated DESC LIMIT 1",
            format!("{}%", root.display()),
        ),
    };
    let sql = format!("SELECT skill_id, path, {trust} FROM skill_records WHERE {clause}");
    let record: Option<(String, String, String)> =
        (|| -> Result<Option<(String, String, String)>, rusqlite::Error> {
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([&param])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            Ok(Some((row.get(0)?, row.get(1)?, row.get(2)?)))
        })()
        .map_err(|e| {
            unknown(format!(
                "cannot read skill_records in {}: {e}",
                store.display()
            ))
        })?;
    let Some((skill_id, path, trust_state)) = record else {
        return Err(unknown(format!(
            "skill upload needs a trusted local skill record in {}; none matches {}",
            store.display(),
            root.display()
        )));
    };
    let stored_root = record_root(Path::new(&path));
    let matches =
        stored_root == root || std::fs::canonicalize(&stored_root).ok().as_deref() == Some(root);
    if !matches {
        return Err(failure(
            "SKILL_RECORD_PATH_MISMATCH",
            format!(
                "the skill record {skill_id} points at {}, not {}",
                stored_root.display(),
                root.display()
            ),
        ));
    }
    let trust_state = trust_state.trim().to_ascii_lowercase();
    if trust_state != "trusted" {
        let actual = if trust_state.is_empty() {
            "unknown".to_string()
        } else {
            trust_state
        };
        return Err(json!({
            "status": "error",
            "code": "SKILL_NOT_TRUSTED",
            "message": "skill upload is blocked until the local skill record reaches trust_state=trusted",
            "required_trust_state": "trusted",
            "actual_trust_state": actual,
            "local_skill_id": skill_id,
        })
        .to_string());
    }
    Ok(Trust { skill_id })
}

fn form_filename(relative: &str) -> String {
    let mut out = String::with_capacity(relative.len());
    for c in relative.chars().filter(|c| !c.is_control()) {
        if c == '"' {
            out.push_str("%22");
        } else {
            out.push(c);
        }
    }
    out
}

fn multipart(fields: &[(String, String)], files: &[(String, Vec<u8>)]) -> (String, Vec<u8>) {
    let boundary = format!("----RustSpaceUpload{}", random_hex());
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    for (relative, bytes) in files {
        let content_type = if is_text(Path::new(relative)) {
            "text/plain"
        } else {
            "application/octet-stream"
        };
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{}\"\r\nContent-Type: {content_type}\r\n\r\n",
                form_filename(relative)
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

/// `POST /skills/upload`. Order is the contract: trust, then secrets, then the
/// wire. A refusal names the files, never the values it found in them.
pub(crate) fn upload_skill(cfg: &Config, args: &JsonObject) -> String {
    let Some(dir) = text_arg(args, "skill_dir") else {
        return local_error("skill_dir is required for action upload_skill");
    };
    let root = match std::fs::canonicalize(dir) {
        Ok(root) => root,
        Err(e) => return failure("SKILL_UPLOAD_READ", format!("cannot read {dir}: {e}")),
    };
    let visibility = text_arg(args, "visibility").unwrap_or("private");
    if !matches!(visibility, "public" | "private") {
        return local_error("visibility must be 'public' or 'private'");
    }
    let origin = match text_arg(args, "origin").unwrap_or("imported") {
        "imported" => "imported",
        "captured" | "capture" => "capture",
        "derived" | "derive" => "derive",
        "fixed" | "fix" => "fix",
        other => {
            return local_error(&format!(
                "origin must be imported, captured/capture, derived/derive, or fixed/fix, not {other}"
            ));
        }
    };
    let package_id = text_arg(args, "cloud_package_id");
    let parent_package = text_arg(args, "cloud_parent_package_id");
    let new_segment = text_arg(args, "cloud_new_package_segment");
    if package_id.is_some() && (parent_package.is_some() || new_segment.is_some()) {
        return local_error(
            "use either cloud_package_id or cloud_parent_package_id plus \
             cloud_new_package_segment, not both",
        );
    }
    if parent_package.is_some() != new_segment.is_some() {
        return local_error(
            "cloud_parent_package_id and cloud_new_package_segment must be provided together",
        );
    }
    if origin != "fix" && package_id.is_none() && parent_package.is_none() {
        return local_error(
            "v2 non-fix uploads require package placement: provide cloud_package_id or \
             cloud_parent_package_id plus cloud_new_package_segment",
        );
    }
    let parents: Vec<&str> = args
        .get("parent_local_skill_ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if matches!(origin, "imported" | "capture") && !parents.is_empty() {
        return local_error(&format!(
            "origin_type='{origin}' must not have parent skill IDs"
        ));
    }
    let parent_clouds = if matches!(origin, "fix" | "derive") {
        // The mapping store is what makes a local parent id resolvable: an
        // import wrote the row, an upload without one cannot name its parent.
        let store = cfg.legacy_store.as_deref().filter(|path| path.is_file());
        let mut clouds = Vec::with_capacity(parents.len());
        let mut missing = Vec::new();
        for local in &parents {
            match store.and_then(|store| crate::store::cloud_id_for_local(store, local)) {
                Some(cloud) => clouds.push(cloud),
                None => missing.push(*local),
            }
        }
        if !missing.is_empty() {
            return json!({
                "status": "error",
                "code": "CLOUD_PARENT_IDS_UNRESOLVED",
                "message": format!(
                    "origin '{origin}' needs every parent local skill id bound to a cloud skill id; \
                     import the parent bundle first (import_skill or import_package_bundle) so the \
                     mapping store gains a row, or upload the parent, then retry"
                ),
                "missing_parent_local_skill_ids": missing,
            })
            .to_string();
        }
        if origin == "derive" && clouds.is_empty() {
            return local_error("origin_type='derive' requires at least 1 parent cloud skill ID");
        }
        if origin == "fix" && clouds.len() != 1 {
            return local_error("origin_type='fix' requires exactly 1 parent cloud skill ID");
        }
        clouds
    } else {
        Vec::new()
    };

    let trust = match require_trusted(cfg, &root) {
        Ok(trust) => trust,
        Err(payload) => return payload,
    };
    let submitted = text_arg(args, "submitted_skill_id")
        .map(str::to_string)
        .unwrap_or_else(|| trust.skill_id.clone());
    let sidecar = std::fs::read_to_string(root.join(".skill_id"))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|id| !id.is_empty());
    if let Some(local) = sidecar
        && local != submitted
    {
        return failure(
            "LOCAL_SKILL_ID_MISMATCH",
            format!("submitted_skill_id must match the local .skill_id ({local})"),
        );
    }

    let mut paths = Vec::new();
    if let Err(payload) = collect_files(&root, 0, &mut paths) {
        return payload;
    }
    if !paths.iter().any(|path| path.ends_with("SKILL.md")) {
        return local_error(&format!("SKILL.md not found in {dir}"));
    }
    let mut total = 0usize;
    let mut files = Vec::with_capacity(paths.len());
    let mut findings = Vec::new();
    for path in &paths {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                return failure(
                    "SKILL_UPLOAD_READ",
                    format!("cannot read {}: {e}", path.display()),
                );
            }
        };
        total = total.saturating_add(bytes.len());
        let relative = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        if is_text(path)
            && let Ok(text) = std::str::from_utf8(&bytes)
            && has_secret(text)
        {
            findings.push(relative.clone());
        }
        files.push((relative, bytes));
    }
    if total > MAX_UPLOAD_BYTES {
        return failure(
            "SKILL_UPLOAD_TOO_LARGE",
            format!("the skill directory is {total} bytes, over the {MAX_UPLOAD_BYTES} byte limit"),
        );
    }
    if !findings.is_empty() {
        return json!({
            "status": "error",
            "code": "SKILL_UPLOAD_REDACTION_BLOCKED",
            "message": "skill upload blocked: secret-like content was found in skill files; \
                        remove or redact it before uploading",
            "files": findings,
            "suggested_action": "remove_or_redact_skill_secrets_then_retry_upload_skill",
            "retryable": false,
        })
        .to_string();
    }

    let mut fields = vec![
        ("submitted_skill_id".to_string(), submitted.clone()),
        ("origin_type".to_string(), origin.to_string()),
        ("requested_visibility".to_string(), visibility.to_string()),
    ];
    for (field, value) in [
        ("owner_agent_id", text_arg(args, "owner_agent_id")),
        ("requested_package_id", package_id),
        ("requested_parent_package_id", parent_package),
        ("requested_new_package_segment", new_segment),
        (
            "snapshot_version_used",
            text_arg(args, "snapshot_version_used"),
        ),
        ("content_diff", text_arg(args, "content_diff")),
    ] {
        if let Some(value) = value {
            fields.push((field.to_string(), value.to_string()));
        }
    }
    // One part per parent, the way the original client writes a list field.
    for cloud_id in &parent_clouds {
        fields.push(("requested_parent_cloud_skill_ids".into(), cloud_id.clone()));
    }
    let (boundary, body) = multipart(&fields, &files);
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let response = match send(
        cfg,
        Request {
            method: "POST",
            path: "/skills/upload",
            accept: "application/json",
            content_type: Some(&content_type),
            body: Some(&body),
            timeout: UPLOAD_TIMEOUT,
        },
    ) {
        Ok(response) => response,
        Err(failure) => return failure.payload,
    };
    let answer: Value = match json_body(&response) {
        Ok(answer) => answer,
        Err(failure) => return failure.payload,
    };
    json!({
        "status": "success",
        "action": "upload_skill",
        "api_version": "v2",
        "cloud_skill_id": answer["cloud_skill_id"].clone(),
        "package_id": answer["package_id"].clone(),
        "package_path": answer["package_path"].clone(),
        "manifest_hash": answer["manifest_hash"].clone(),
        "local_skill_id": submitted,
        "requested_visibility": visibility,
        "file_count": files.len(),
    })
    .to_string()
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
        serve_bytes(reply.map(String::into_bytes), seen)
    }

    /// The same server with a byte body, for the zip bundles.
    fn serve_bytes(reply: Option<Vec<u8>>, seen: Seen) -> String {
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
                        let _ = stream.write_all(&reply);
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

    /// A server that answers with a body of no declared length and never stops
    /// writing: only the client's own bound can end this, not the peer.
    fn serve_endless(seen: Seen) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            seen.requests
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request[..read]).to_string());
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n");
            let chunk = vec![b' '; 1024 * 1024];
            // Stops when the client hangs up, which is exactly what is tested.
            while stream.write_all(&chunk).is_ok() {}
        });
        format!("http://{addr}")
    }

    /// An answer whose body is binary, for the bundle downloads.
    fn http_zip(body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    /// A scratch directory per test, so two runs cannot see each other.
    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rustspace-cloud-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn deflate_bytes(content: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(content).unwrap();
        encoder.finish().unwrap()
    }

    /// A zip with `(name, content, method)` entries and `mode` set on every
    /// entry, so a test can plant a symlink or an unknown method.
    fn zip_modes(entries: &[(&str, &[u8], u16)], mode: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, content, method) in entries {
            let offset = out.len() as u32;
            let crc = crc32(content);
            let payload = if *method == 8 {
                deflate_bytes(content)
            } else {
                content.to_vec()
            };
            out.extend_from_slice(&ZIP_LOCAL.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&payload);

            central.extend_from_slice(&ZIP_CENTRAL.to_le_bytes());
            central.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&(mode << 16).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let directory = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&ZIP_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&directory.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn zip_bytes(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
        zip_modes(entries, 0o100_644)
    }

    /// Flip the CRC of the first central-directory entry, so extraction sees a
    /// mismatch without the archive itself being malformed.
    fn corrupt_crc(zip: &mut [u8]) {
        let at = (0..zip.len().saturating_sub(4))
            .find(|&i| u32_at(zip, i) == Some(ZIP_CENTRAL))
            .expect("central header");
        zip[at + 16] ^= 0xFF;
    }

    /// A minimal legacy store: one `skill_records` row for `skill_path`.
    fn legacy_store(dir: &Path, skill_path: &Path, trust: &str) -> PathBuf {
        let db = dir.join("skillrouter.db");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE skill_records (
                 skill_id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '',
                 path TEXT NOT NULL DEFAULT '', is_active INTEGER NOT NULL DEFAULT 1,
                 last_updated TEXT NOT NULL DEFAULT '',
                 trust_state TEXT NOT NULL DEFAULT '');",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO skill_records (skill_id, name, path, trust_state)
             VALUES ('alpha__imp_1', 'alpha', ?1, ?2)",
            rusqlite::params![skill_path.display().to_string(), trust],
        )
        .unwrap();
        db
    }

    /// A skill directory with `SKILL.md` and one nested file.
    fn skill_dir(root: &Path, body: &str) -> PathBuf {
        let dir = root.join("skills/alpha");
        std::fs::create_dir_all(dir.join("refs")).unwrap();
        std::fs::write(dir.join("SKILL.md"), body).unwrap();
        std::fs::write(dir.join("refs/notes.md"), "notes").unwrap();
        dir
    }

    fn payload(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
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
    fn recall_sends_the_documented_body_and_returns_results_as_is() {
        let seen = Seen::default();
        let answer = r#"{"search_id":"s_1","packages":[{"cloud_package_id":"pk_1","score":0.9}]}"#;
        let url = serve(Some(http(200, answer)), seen.clone());
        let out: Value = serde_json::from_str(&recall(
            &cfg(&url, KEY),
            &args(json!({"query": "validate csv", "limit": 5, "task_id": "t_1"})),
        ))
        .unwrap();
        assert_eq!(out, payload(answer));

        let request = seen.last();
        assert!(
            request.starts_with("POST /api/v2/recall/search HTTP/1.1\r\n"),
            "{request}"
        );
        let body: Value = serde_json::from_str(&seen.body()).unwrap();
        assert_eq!(body["query"], "validate csv");
        assert_eq!(body["limit"], 5);
        assert_eq!(body["audience"], "requester_visible");
        assert_eq!(body["task_id"], "t_1");
        assert!(
            body["request_id"].as_str().unwrap().starts_with("recall-"),
            "{body}"
        );
    }

    #[test]
    fn recall_refuses_a_bad_limit_and_a_missing_query() {
        let cfg = cfg("http://127.0.0.1:1", KEY);
        for value in [
            json!({"query": "x", "limit": 0}),
            json!({"query": "x", "limit": 51}),
            json!({"limit": 5}),
        ] {
            let out: Value = serde_json::from_str(&recall(&cfg, &args(value))).unwrap();
            assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
        }
    }

    #[test]
    fn pull_projection_sends_the_selected_ids() {
        let seen = Seen::default();
        let answer = r#"{"pulls":[{"cloud_package_id":"pk_1","bundle_url":"u"}]}"#;
        let url = serve(Some(http(200, answer)), seen.clone());
        let out: Value = serde_json::from_str(&pull_projection(
            &cfg(&url, KEY),
            &args(json!({"search_id": "s_1", "package_ids": ["pk_1", "pk_2"]})),
        ))
        .unwrap();
        assert_eq!(out, payload(answer));

        let request = seen.last();
        assert!(
            request.starts_with("POST /api/v2/packages/pull HTTP/1.1\r\n"),
            "{request}"
        );
        let body: Value = serde_json::from_str(&seen.body()).unwrap();
        assert_eq!(body["search_id"], "s_1");
        assert_eq!(body["package_ids"], json!(["pk_1", "pk_2"]));
        assert_eq!(body["audience"], "requester_visible");
        assert!(
            body["request_id"]
                .as_str()
                .unwrap()
                .starts_with("package-pull-"),
            "{body}"
        );
    }

    #[test]
    fn pull_projection_refuses_an_empty_search_id_or_bad_ids() {
        let cfg = cfg("http://127.0.0.1:1", KEY);
        let too_many: Vec<String> = (0..51).map(|i| format!("pk_{i}")).collect();
        for value in [
            json!({"search_id": "", "package_ids": ["pk_1"]}),
            json!({"search_id": "s_1", "package_ids": []}),
            json!({"search_id": "s_1", "package_ids": ["ok", ""]}),
            json!({"search_id": "s_1", "package_ids": too_many}),
            json!({"package_ids": ["pk_1"]}),
        ] {
            let out: Value = serde_json::from_str(&pull_projection(&cfg, &args(value))).unwrap();
            assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
        }
    }

    #[test]
    fn extract_checks_crc_and_size_then_writes() {
        let root = scratch("crc");
        let bundle = zip_bytes(&[("a.txt", b"hello crc", 0), ("b.txt", b"more bytes here", 8)]);
        let files = extract_zip(&bundle, &root, BUNDLE_LIMITS).unwrap();
        assert_eq!(files, vec!["a.txt".to_string(), "b.txt".to_string()]);

        let mut bad = bundle.clone();
        corrupt_crc(&mut bad);
        let err = extract_zip(&bad, &root, BUNDLE_LIMITS).unwrap_err();
        assert!(err.contains("CLOUD_BUNDLE_CRC"), "{err}");
        assert!(err.contains("a.txt"), "the error names the file: {err}");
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
        let url = versioned_url(&cfg.cloud_url, "v2", "/smoke");
        match http_request(&HttpRequest {
            method: "GET",
            url: &url,
            headers: vec![("X-API-Key".into(), cfg.cloud_api_key.clone())],
            body: None,
            timeout,
            max_body: MAX_RESPONSE_BYTES,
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
    fn https_is_tried_instead_of_refused_by_scheme() {
        // Port 1 on loopback refuses at once: the scheme is accepted and the
        // failure is the connection, not a "https is not supported" refusal.
        let out: Value =
            serde_json::from_str(&verify_key(&cfg("https://127.0.0.1:1", KEY))).unwrap();
        assert_eq!(out["code"], "CLOUD_UNAVAILABLE");
        let message = out["message"].as_str().unwrap();
        assert!(message.contains("connect 127.0.0.1:1"), "{message}");
        assert!(!message.contains("https is not supported"), "{message}");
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
    fn versioned_url_joins_the_version_prefix() {
        assert_eq!(
            versioned_url("https://cloud.example/", "v2", "/skills/search"),
            "https://cloud.example/api/v2/skills/search"
        );
        assert_eq!(
            versioned_url("http://127.0.0.1:8080", "v2", "smoke"),
            "http://127.0.0.1:8080/api/v2/smoke"
        );
        // The v1 agent calls share the join.
        assert_eq!(
            versioned_url("https://cloud.example/", "v1", "/agents"),
            "https://cloud.example/api/v1/agents"
        );
    }

    // -------------------------------------------------- account and agent keys

    /// The request line and headers, lowercased: a test can then ask about the
    /// method, the path and a header without caring where it sits.
    fn request_head(request: &str) -> String {
        request
            .split_once("\r\n\r\n")
            .map(|(head, _)| head)
            .unwrap_or(request)
            .to_lowercase()
    }

    #[test]
    fn register_posts_email_and_password_and_presents_no_credential() {
        let seen = Seen::default();
        let url = serve(
            Some(http(201, r#"{"user_id":"u_1","email":"a@b.c"}"#)),
            seen.clone(),
        );
        // The configured key is not the account's business and must not travel.
        let out = payload(&auth_register(
            &cfg(&url, KEY),
            &args(json!({"email": " a@b.c ", "password": "long-enough"})),
        ));
        assert_eq!(out["user_id"], "u_1");
        let head = request_head(&seen.last());
        assert!(
            head.starts_with("post /api/v2/auth/users/register http/1.1"),
            "{head}"
        );
        assert!(!head.contains("authorization"), "{head}");
        assert!(!head.contains("x-api-key"), "{head}");
        assert_eq!(
            payload(&seen.body()),
            json!({"email": "a@b.c", "password": "long-enough"})
        );
    }

    #[test]
    fn login_posts_to_the_login_path() {
        let seen = Seen::default();
        let url = serve(
            Some(http(
                200,
                r#"{"access_token":"tok","token_type":"bearer","user_id":"u_1"}"#,
            )),
            seen.clone(),
        );
        let out = payload(&auth_login(
            &cfg(&url, KEY),
            &args(json!({"email": "a@b.c", "password": "long-enough"})),
        ));
        assert_eq!(out["access_token"], "tok");
        let head = request_head(&seen.last());
        assert!(
            head.starts_with("post /api/v2/auth/users/login http/1.1"),
            "{head}"
        );
        assert!(!head.contains("x-api-key"), "{head}");
    }

    #[test]
    fn a_success_body_that_echoes_the_password_is_scrubbed_too() {
        let seen = Seen::default();
        let url = serve(
            Some(http(
                200,
                r#"{"user_id":"u_1","echo":"long-enough","token":"tok"}"#,
            )),
            seen,
        );
        let out = auth_login(
            &cfg(&url, KEY),
            &args(json!({"email": "a@b.c", "password": "long-enough"})),
        );
        assert!(!out.contains("long-enough"), "{out}");
        assert!(out.contains("<redacted>"), "{out}");
        assert!(out.contains("\"user_id\":\"u_1\""), "{out}");
        assert!(out.contains("\"token\":\"tok\""), "{out}");
    }

    #[test]
    fn an_endless_answer_is_refused_at_the_read_bound() {
        let seen = Seen::default();
        let url = serve_endless(seen.clone());
        let started = std::time::Instant::now();
        let out = payload(&package_root(&cfg(&url, KEY)));
        assert_eq!(out["code"], "CLOUD_RESPONSE_TOO_LARGE", "{out}");
        assert!(
            out["message"].as_str().unwrap().contains("byte limit"),
            "{out}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the bound, not the 30 s timeout, has to end the read"
        );
        assert!(
            seen.last().contains("GET /api/v2/packages/root"),
            "{}",
            seen.last()
        );
    }

    #[test]
    fn bootstrap_sends_no_credential_and_returns_the_one_time_key() {
        let seen = Seen::default();
        let answer =
            r#"{"api_key":"sk-one-time","agent":{"agent_id":"ag_1"},"owner":{"email":"a@b.c"}}"#;
        let url = serve(Some(http(201, answer)), seen.clone());
        let out = payload(&agent_bootstrap(
            &cfg(&url, KEY),
            &args(json!({
                "email": "a@b.c",
                "password": "long-enough",
                "agent_name": "my-agent",
            })),
        ));
        // The key is the answer and is handed back as it came.
        assert_eq!(out["api_key"], "sk-one-time");
        let head = request_head(&seen.last());
        assert!(
            head.starts_with("post /api/v2/auth/agent-bootstrap http/1.1"),
            "{head}"
        );
        assert!(
            !head.contains("authorization"),
            "bootstrap takes no token: {head}"
        );
        assert!(
            !head.contains("x-api-key"),
            "bootstrap takes no key at all, not even the configured one: {head}"
        );
        assert_eq!(
            payload(&seen.body())["agent_name"],
            "my-agent",
            "the name travels"
        );

        // Absent, the agent name is the configured default, as in the original.
        let seen = Seen::default();
        let url = serve(Some(http(201, answer)), seen.clone());
        let _ = agent_bootstrap(
            &cfg(&url, KEY),
            &args(json!({"email": "a@b.c", "password": "long-enough"})),
        );
        assert_eq!(
            payload(&seen.body())["agent_name"],
            crate::config::DEFAULT_CLOUD_AGENT_NAME
        );
    }

    #[test]
    fn agent_calls_use_v1_with_the_user_bearer() {
        let seen = Seen::default();
        let url = serve(
            Some(http(200, r#"[{"agent_id":"ag_1","name":"n"}]"#)),
            seen.clone(),
        );
        let config = cfg(&url, KEY);

        let out = payload(&agents_list(&config, &args(json!({"access_token": "tok"}))));
        assert_eq!(out[0]["agent_id"], "ag_1");
        let head = request_head(&seen.last());
        assert!(head.starts_with("get /api/v1/agents http/1.1"), "{head}");
        assert!(head.contains("authorization: bearer tok"), "{head}");
        assert!(
            !head.contains(KEY),
            "the user token, not the configured key: {head}"
        );

        let _ = agent_create(
            &config,
            &args(json!({"access_token": "tok", "name": "agent-x"})),
        );
        let head = request_head(&seen.last());
        assert!(head.starts_with("post /api/v1/agents http/1.1"), "{head}");
        assert!(head.contains("authorization: bearer tok"), "{head}");
        assert_eq!(payload(&seen.body()), json!({"name": "agent-x"}));

        // Anything but an unreserved character is percent-encoded.
        let _ = agent_rotate_key(
            &config,
            &args(json!({"access_token": "tok", "agent_id": "ag 1/2"})),
        );
        let request = seen.last();
        assert!(
            request.starts_with("POST /api/v1/agents/ag%201%2F2/rotate-key HTTP/1.1"),
            "{request}"
        );
        assert!(request_head(&request).contains("authorization: bearer tok"));
        assert!(
            seen.body().is_empty(),
            "rotate sends no body: {}",
            seen.body()
        );
    }

    #[test]
    fn me_takes_a_bearer_or_an_agent_key_and_refuses_both_at_once() {
        let seen = Seen::default();
        let url = serve(
            Some(http(200, r#"{"user_id":"u_1","kind":"user"}"#)),
            seen.clone(),
        );
        let config = cfg(&url, "configured-key");

        let out = payload(&auth_me(&config, &args(json!({"api_key": "sk-agent"}))));
        assert_eq!(out["kind"], "user");
        let head = request_head(&seen.last());
        assert!(head.starts_with("get /api/v1/auth/me http/1.1"), "{head}");
        assert!(head.contains("x-api-key: sk-agent"), "{head}");
        assert!(!head.contains("authorization"), "{head}");

        let _ = auth_me(&config, &args(json!({"access_token": "tok"})));
        let head = request_head(&seen.last());
        assert!(head.contains("authorization: bearer tok"), "{head}");
        assert!(!head.contains("x-api-key"), "{head}");

        let refused = payload(&auth_me(
            &config,
            &args(json!({"access_token": "tok", "api_key": "sk-agent"})),
        ));
        assert_eq!(refused["code"], "CLOUD_INVALID_ARGUMENT", "{refused}");
    }

    #[test]
    fn auth_arguments_are_refused_before_any_request() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        let config = cfg(&url, KEY);
        for refused in [
            auth_register(
                &config,
                &args(json!({"email": "  ", "password": "long-enough"})),
            ),
            auth_register(&config, &args(json!({"email": "a@b.c", "password": ""}))),
            auth_register(&config, &args(json!({"email": "a@b.c"}))),
            auth_login(
                &config,
                &args(json!({"email": "a@b.c", "password": "short"})),
            ),
            auth_login(
                &config,
                &args(json!({"email": "a@b.c", "password": "a".repeat(73)})),
            ),
            agent_bootstrap(
                &config,
                &args(json!({
                    "email": "a@b.c",
                    "password": "long-enough",
                    "agent_name": "   ",
                })),
            ),
            agents_list(&config, &args(json!({}))),
            agent_create(&config, &args(json!({"access_token": "t", "name": " "}))),
            agent_rotate_key(&config, &args(json!({"access_token": "t", "agent_id": ""}))),
            auth_me(&config, &args(json!({}))),
        ] {
            let out = payload(&refused);
            assert_eq!(out["status"], "error", "{refused}");
            assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{refused}");
        }
        assert!(seen.last().is_empty(), "no request reached the server");
    }

    #[test]
    fn a_server_error_keeps_its_shape_but_never_the_password() {
        let seen = Seen::default();
        let url = serve(
            Some(http(
                401,
                r#"{"code":"BAD_CREDENTIALS","message":"wrong password for long-enough","request_id":"r_1"}"#,
            )),
            seen,
        );
        let out = payload(&auth_login(
            &cfg(&url, KEY),
            &args(json!({"email": "a@b.c", "password": "long-enough"})),
        ));
        assert_eq!(out["status"], "error");
        assert_eq!(out["code"], "BAD_CREDENTIALS");
        assert_eq!(out["status_code"], 401);
        assert_eq!(out["request_id"], "r_1");
        assert!(!out.to_string().contains("long-enough"), "{out}");
        assert!(
            out["message"].as_str().unwrap().contains("<redacted>"),
            "{out}"
        );
    }

    // -------------------------------------------------------------- bundles

    #[test]
    fn import_skill_writes_the_bundle_under_the_target() {
        let seen = Seen::default();
        let bundle = zip_bytes(&[
            ("SKILL.md", b"# alpha", 0),
            ("refs/notes.md", b"nested body", 8),
        ]);
        let url = serve_bytes(Some(http_zip(&bundle)), seen.clone());
        let root = scratch("import-skill");
        let target = root.join("target");
        let out = payload(&import_skill(
            &cfg(&url, KEY),
            &args(json!({"cloud_skill_id": "cs_1", "target_dir": target.display().to_string()})),
        ));

        assert_eq!(out["status"], "success");
        assert_eq!(out["cloud_skill_id"], "cs_1");
        assert_eq!(out["audience"], "requester_visible");
        assert_eq!(out["file_count"], 2);
        assert_eq!(out["files"][0], "SKILL.md");
        assert!(out["next"].as_str().unwrap().contains("rustspace index"));
        assert_eq!(
            std::fs::read_to_string(target.join("refs/notes.md")).unwrap(),
            "nested body"
        );
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/skills/cs_1/bundle?audience=requester_visible"),
            "{request}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_package_bundle_reads_the_packages_path() {
        let seen = Seen::default();
        let bundle = zip_bytes(&[("SKILL.md", b"# pkg", 0)]);
        let url = serve_bytes(Some(http_zip(&bundle)), seen.clone());
        let root = scratch("import-package");
        let out = payload(&import_package_bundle(
            &cfg(&url, KEY),
            &args(json!({
                "cloud_package_id": "pk_1/2",
                "audience": "owner",
                "target_dir": root.display().to_string(),
            })),
        ));
        assert_eq!(out["status"], "success");
        assert_eq!(out["cloud_package_id"], "pk_1/2");
        assert_eq!(
            seen.last().lines().next().unwrap_or_default().to_string(),
            "GET /api/v2/packages/pk_1%2F2/bundle?audience=owner HTTP/1.1"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_defaults_to_imports_beside_the_index_database() {
        let seen = Seen::default();
        let url = serve_bytes(Some(http_zip(&zip_bytes(&[("SKILL.md", b"# a", 0)]))), seen);
        let root = scratch("import-default");
        let mut config = cfg(&url, "");
        config.index_db = root.join("index.db");
        let out = payload(&import_skill(
            &config,
            &args(json!({"cloud_skill_id": "cs_2"})),
        ));
        assert_eq!(out["target_dir_defaulted"], true);
        assert!(root.join("imports/SKILL.md").is_file());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_refuses_traversal_and_absolute_names() {
        let root = scratch("traversal");
        let target = root.join("target");
        std::fs::create_dir_all(&target).unwrap();
        for name in [
            "../escape.txt",
            "/etc/escape.txt",
            "a/../../escape.txt",
            "..\\escape.txt",
        ] {
            let bundle = zip_bytes(&[(name, b"x", 0)]);
            let out = payload(
                &extract_zip(&bundle, &target, BUNDLE_LIMITS)
                    .expect_err("the entry must be refused"),
            );
            assert_eq!(out["code"], "CLOUD_BUNDLE_UNSAFE_PATH", "{name}");
        }
        assert!(!root.join("escape.txt").exists());
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_refuses_a_symlink_entry() {
        let root = scratch("symlink");
        let target = root.join("target");
        std::fs::create_dir_all(&target).unwrap();
        // 0o120_777 is a symlink in the Unix mode bits the central directory carries.
        let bundle = zip_modes(&[("link", b"/etc/passwd", 0)], 0o120_777);
        let out = payload(
            &extract_zip(&bundle, &target, BUNDLE_LIMITS)
                .expect_err("a symlink entry must be refused"),
        );
        assert_eq!(out["code"], "CLOUD_BUNDLE_UNSAFE_PATH");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_refuses_too_many_files_and_an_oversized_file() {
        let root = scratch("limits");
        let target = root.join("target");
        std::fs::create_dir_all(&target).unwrap();
        let limits = Limits {
            files: 1,
            file_bytes: 8,
            total_bytes: 16,
        };
        let many = zip_bytes(&[("a.md", b"a", 0), ("b.md", b"b", 0)]);
        let out = payload(&extract_zip(&many, &target, limits).err().unwrap());
        assert_eq!(out["code"], "CLOUD_BUNDLE_TOO_LARGE");
        assert!(out["message"].as_str().unwrap().contains("file limit"));

        let big = zip_bytes(&[("a.md", b"0123456789", 0)]);
        let out = payload(&extract_zip(&big, &target, limits).err().unwrap());
        assert_eq!(out["code"], "CLOUD_BUNDLE_TOO_LARGE");
        assert!(out["message"].as_str().unwrap().contains("per-file limit"));
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_refuses_a_broken_zip_and_an_unknown_method() {
        let root = scratch("broken");
        let out = payload(
            &extract_zip(b"not a zip at all", &root, BUNDLE_LIMITS)
                .err()
                .unwrap(),
        );
        assert_eq!(out["code"], "CLOUD_BUNDLE_INVALID");

        let odd = zip_modes(&[("a.md", b"a", 99)], 0o100_644);
        let out = payload(&extract_zip(&odd, &root, BUNDLE_LIMITS).err().unwrap());
        assert_eq!(out["code"], "CLOUD_BUNDLE_INVALID");
        assert!(out["message"].as_str().unwrap().contains("method 99"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_failed_import_leaves_the_error_payload_from_the_server() {
        let url = serve(Some(http(404, r#"{"code":"NOT_FOUND"}"#)), Seen::default());
        let root = scratch("import-404");
        let out = payload(&import_skill(
            &cfg(&url, KEY),
            &args(json!({"cloud_skill_id": "cs_x", "target_dir": root.display().to_string()})),
        ));
        assert_eq!(out["status"], "error");
        assert_eq!(out["status_code"], 404);
        std::fs::remove_dir_all(&root).ok();
    }

    // -------------------------------------------------------------- uploads

    fn upload_args(dir: &Path) -> JsonObject {
        args(json!({
            "skill_dir": dir.display().to_string(),
            "cloud_package_id": "pk_3",
        }))
    }

    fn upload_reply() -> String {
        http(
            200,
            r#"{"cloud_skill_id":"cs_9","package_id":"pk_3","package_path":"root/quality","manifest_hash":"mh_1"}"#,
        )
    }

    #[test]
    fn upload_sends_multipart_with_the_key_and_reports_the_binding() {
        let seen = Seen::default();
        let url = serve(Some(upload_reply()), seen.clone());
        let root = scratch("upload");
        let dir = skill_dir(&root, "# alpha\nbody");
        let db = legacy_store(&root, &dir.join("SKILL.md"), "trusted");
        let mut config = cfg(&url, KEY);
        config.legacy_store = Some(db);

        let out = payload(&upload_skill(&config, &upload_args(&dir)));
        assert_eq!(out["status"], "success");
        assert_eq!(out["cloud_skill_id"], "cs_9");
        assert_eq!(out["package_id"], "pk_3");
        assert_eq!(out["package_path"], "root/quality");
        assert_eq!(out["manifest_hash"], "mh_1");
        assert_eq!(out["local_skill_id"], "alpha__imp_1");
        assert_eq!(out["file_count"], 2);
        assert!(!out.to_string().contains(KEY), "{out}");

        let request = seen.last();
        assert!(
            request.starts_with("POST /api/v2/skills/upload "),
            "{request}"
        );
        assert!(
            request.contains("X-API-Key: cloud-key-do-not-print"),
            "{request}"
        );
        assert!(
            request.contains("Content-Type: multipart/form-data; boundary=----RustSpaceUpload"),
            "{request}"
        );
        let body = seen.body();
        assert!(body.contains(r#"name="submitted_skill_id""#), "{body}");
        assert!(body.contains(r#"name="requested_visibility""#), "{body}");
        assert!(body.contains(r#"name="requested_package_id""#), "{body}");
        assert!(body.contains("pk_3"), "{body}");
        assert!(body.contains(r#"filename="SKILL.md""#), "{body}");
        assert!(body.contains(r#"filename="refs/notes.md""#), "{body}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upload_works_without_a_key() {
        let seen = Seen::default();
        let url = serve(Some(upload_reply()), seen.clone());
        let root = scratch("upload-nokey");
        let dir = skill_dir(&root, "# alpha");
        let db = legacy_store(&root, &dir.join("SKILL.md"), "trusted");
        let mut config = cfg(&url, "");
        config.legacy_store = Some(db);
        let out = payload(&upload_skill(&config, &upload_args(&dir)));
        assert_eq!(out["status"], "success");
        let request = seen.last();
        assert!(!request.to_lowercase().contains("x-api-key"), "{request}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upload_refuses_an_untrusted_record_before_any_request() {
        let seen = Seen::default();
        let url = serve(Some(upload_reply()), seen.clone());
        let root = scratch("upload-untrusted");
        let dir = skill_dir(&root, "# alpha");
        let db = legacy_store(&root, &dir.join("SKILL.md"), "provisional");
        let mut config = cfg(&url, KEY);
        config.legacy_store = Some(db);
        let out = payload(&upload_skill(&config, &upload_args(&dir)));
        assert_eq!(out["status"], "error");
        assert_eq!(out["code"], "SKILL_NOT_TRUSTED");
        assert_eq!(out["required_trust_state"], "trusted");
        assert_eq!(out["actual_trust_state"], "provisional");
        assert!(seen.last().is_empty(), "no request may be sent");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upload_refuses_without_a_local_record() {
        let seen = Seen::default();
        let url = serve(Some(upload_reply()), seen.clone());
        let root = scratch("upload-norecord");
        let dir = skill_dir(&root, "# alpha");
        let db = legacy_store(&root, &root.join("other/SKILL.md"), "trusted");
        let mut config = cfg(&url, KEY);
        config.legacy_store = Some(db);
        let out = payload(&upload_skill(&config, &upload_args(&dir)));
        assert_eq!(out["code"], "SKILL_TRUST_UNKNOWN");
        assert!(seen.last().is_empty(), "no request may be sent");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upload_refuses_a_secret_and_never_echoes_it() {
        let seen = Seen::default();
        let url = serve(Some(upload_reply()), seen.clone());
        let root = scratch("upload-secret");
        let dir = skill_dir(
            &root,
            "# alpha\n-----BEGIN OPENSSH PRIVATE KEY-----\nkey material\n",
        );
        std::fs::write(dir.join("refs/notes.md"), "API_KEY=abc123def\n").unwrap();
        let db = legacy_store(&root, &dir.join("SKILL.md"), "trusted");
        let mut config = cfg(&url, KEY);
        config.legacy_store = Some(db);

        let out = payload(&upload_skill(&config, &upload_args(&dir)));
        assert_eq!(out["status"], "error");
        assert_eq!(out["code"], "SKILL_UPLOAD_REDACTION_BLOCKED");
        let files = out["files"].as_array().unwrap();
        assert!(files.iter().any(|f| f == "SKILL.md"), "{out}");
        assert!(files.iter().any(|f| f == "refs/notes.md"), "{out}");
        let text = out.to_string();
        assert!(!text.contains("abc123def"), "a secret value leaked: {text}");
        assert!(
            !text.contains("OPENSSH PRIVATE KEY"),
            "a secret value leaked"
        );
        assert!(seen.last().is_empty(), "no request may be sent");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upload_requires_package_placement_and_a_known_origin() {
        let root = scratch("upload-args");
        let dir = skill_dir(&root, "# alpha");
        let config = cfg("http://127.0.0.1:1", KEY);
        let out = payload(&upload_skill(
            &config,
            &args(json!({"skill_dir": dir.display().to_string()})),
        ));
        assert!(
            out["message"]
                .as_str()
                .unwrap()
                .contains("package placement")
        );
        let out = payload(&upload_skill(
            &config,
            &args(json!({
                "skill_dir": dir.display().to_string(),
                "cloud_package_id": "pk_3",
                "origin": "nonsense",
            })),
        ));
        assert!(out["message"].as_str().unwrap().contains("origin must be"));
        let out = payload(&upload_skill(
            &config,
            &args(json!({
                "skill_dir": dir.display().to_string(),
                "cloud_package_id": "pk_3",
                "origin": "fix",
                "parent_local_skill_ids": ["a"],
            })),
        ));
        assert_eq!(out["code"], "CLOUD_PARENT_IDS_UNRESOLVED");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn import_binds_every_skill_and_a_reimport_updates_the_same_rows() {
        let seen = Seen::default();
        let bundle = zip_bytes(&[
            ("skills/cs_a/SKILL.md", b"# alpha", 0),
            ("skills/cs_b/SKILL.md", b"# beta", 0),
            ("skills/cs_b/refs/x.md", b"notes", 8),
            ("manifest.json", b"{}", 0),
        ]);
        let url = serve_bytes(Some(http_zip(&bundle)), seen.clone());
        let root = scratch("import-bindings");
        let db = root.join("openspace.db");
        rusqlite::Connection::open(&db).unwrap();
        let mut config = cfg(&url, KEY);
        config.legacy_store = Some(db.clone());
        let target = root.join("target");
        let call = |config: &Config| {
            payload(&import_package_bundle(
                config,
                &args(json!({
                    "cloud_package_id": "pk_1",
                    "target_dir": target.display().to_string(),
                })),
            ))
        };

        let out = call(&config);
        assert_eq!(out["status"], "success");
        let bound = out["local_skills"].as_array().unwrap();
        assert_eq!(bound.len(), 2, "one row per imported skill: {out}");
        assert_eq!(bound[0]["cloud_skill_id"], "cs_a");
        assert_eq!(bound[1]["cloud_skill_id"], "cs_b");
        assert!(
            bound[0]["local_skill_id"]
                .as_str()
                .unwrap()
                .starts_with("cs_a__imp_")
        );
        assert!(
            bound[0]["local_path"]
                .as_str()
                .unwrap()
                .ends_with("target/skills/cs_a")
        );

        let rows = |db: &Path| {
            let conn = rusqlite::Connection::open(db).unwrap();
            let mut stmt = conn
                .prepare(
                    "SELECT local_skill_id, cloud_skill_id, local_path, sync_state,
                            last_pulled_at, package_path_at_pull, package_id_at_pull,
                            local_content_hash
                     FROM skill_cloud_bindings ORDER BY cloud_skill_id",
                )
                .unwrap();
            let mapped = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                })
                .unwrap();
            mapped.filter_map(Result::ok).collect::<Vec<_>>()
        };
        let first_rows = rows(&db);
        assert_eq!(first_rows.len(), 2);
        let (local_a, cloud_a, path_a, state, pulled, pkg_path, pkg_id, hash) = &first_rows[0];
        assert_eq!(cloud_a, "cs_a");
        assert!(path_a.ends_with("target/skills/cs_a"), "{path_a}");
        assert_eq!(state, "clean");
        assert!(pulled.ends_with('Z'), "{pulled}");
        assert_eq!(pkg_path.as_deref(), Some("pk_1"));
        assert_eq!(pkg_id, &None, "no package id came in the answer, so NULL");
        assert_eq!(hash, &None, "no content hash is invented");

        // The same import again: same rows, same local ids.
        let out = call(&config);
        assert_eq!(out["local_skills"].as_array().unwrap().len(), 2);
        let second_rows = rows(&db);
        assert_eq!(second_rows.len(), 2, "a re-import updates, it does not add");
        assert_eq!(second_rows[0].0, *local_a);

        assert_eq!(
            crate::store::cloud_id_for_local(&db, local_a).as_deref(),
            Some("cs_a")
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn upload_fix_sends_the_parent_cloud_id_from_the_mapping_store() {
        let seen = Seen::default();
        let url = serve(Some(upload_reply()), seen.clone());
        let root = scratch("upload-fix");
        let dir = skill_dir(&root, "# alpha");
        let db = legacy_store(&root, &dir.join("SKILL.md"), "trusted");
        let mut config = cfg(&url, KEY);
        config.legacy_store = Some(db.clone());
        let dir_text = dir.display().to_string();
        assert!(crate::store::record_cloud_binding(
            &db,
            &crate::store::CloudBinding {
                local_skill_id: "alpha__imp_1",
                cloud_skill_id: "cs_parent",
                local_path: &dir_text,
                package_path: None,
            }
        ));

        let out = payload(&upload_skill(
            &config,
            &args(json!({
                "skill_dir": dir.display().to_string(),
                "cloud_package_id": "pk_3",
                "origin": "fix",
                "parent_local_skill_ids": ["alpha__imp_1"],
            })),
        ));
        assert_eq!(out["status"], "success", "{out}");
        let body = seen.body();
        assert!(
            body.contains("name=\"requested_parent_cloud_skill_ids\""),
            "{body}"
        );
        assert!(body.contains("\r\n\r\ncs_parent\r\n"), "{body}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn package_root_reads_the_tree_entry_point() {
        let seen = Seen::default();
        let body = r#"{"package_id":"pk_1","package_path":"root","package_kind":"root"}"#;
        let url = serve(Some(http(200, body)), seen.clone());
        let out = payload(&package_root(&cfg(&url, KEY)));
        assert_eq!(
            out,
            payload(body),
            "the cloud answer is returned as it arrives"
        );
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/packages/root HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains(&format!("X-API-Key: {KEY}")), "{request}");
    }

    #[test]
    fn domain_index_reads_every_node() {
        let seen = Seen::default();
        let body = r#"{"snapshot_version":"sv_7","nodes":[{"package_id":"pk_1","package_kind":"sub-domain"}]}"#;
        let url = serve(Some(http(200, body)), seen.clone());
        let out = payload(&domain_index(&cfg(&url, "")));
        assert_eq!(out, payload(body));
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/packages/domain-index HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(!request.contains("X-API-Key"), "{request}");
    }

    #[test]
    fn package_children_sends_both_paginations_with_the_python_defaults() {
        let seen = Seen::default();
        let body = r#"{"child_packages":[],"skills":[]}"#;
        let url = serve(Some(http(200, body)), seen.clone());
        let out = payload(&package_children(
            &cfg(&url, KEY),
            &args(json!({"package_id": "pk_1"})),
        ));
        assert_eq!(out, payload(body));
        let request = seen.last();
        assert!(
            request.starts_with(
                "GET /api/v2/packages/pk_1/children?audience=requester_visible&child_packages_limit=50&skills_limit=50 HTTP/1.1\r\n"
            ),
            "{request}"
        );
    }

    #[test]
    fn package_children_sends_the_cursors_and_the_limits_it_was_given() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        package_children(
            &cfg(&url, ""),
            &args(json!({
                "package_id": "pk_1",
                "audience": "owner",
                "child_packages_cursor": "c 1",
                "child_packages_limit": 5,
                "skills_cursor": "s/2",
                "skills_limit": 200,
            })),
        );
        let request = seen.last();
        assert!(
            request.starts_with(
                "GET /api/v2/packages/pk_1/children?audience=owner&child_packages_cursor=c%201&child_packages_limit=5&skills_cursor=s%2F2&skills_limit=200 HTTP/1.1\r\n"
            ),
            "{request}"
        );
    }

    #[test]
    fn package_children_encodes_the_id_like_quote_safe_empty() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        package_children(&cfg(&url, ""), &args(json!({"package_id": "pk 1/2"})));
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/packages/pk%201%2F2/children?"),
            "{request}"
        );
    }

    #[test]
    fn the_tree_refuses_a_blank_id_and_an_out_of_range_page_before_any_request() {
        // A dead port: nothing listens, so a request would fail loudly instead.
        // Seeing CLOUD_INVALID_ARGUMENT therefore proves the refusal happened
        // before the wire.
        let config = cfg("http://127.0.0.1:1", KEY);
        for blank in [
            args(json!({"package_id": "  "})),
            args(json!({"package_id": ""})),
            args(json!({"package_id": null})),
        ] {
            let out = payload(&package_children(&config, &blank));
            assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
            assert!(out["message"].as_str().unwrap().contains("package_id"));
        }
        for (name, value) in [
            ("child_packages_limit", 0),
            ("child_packages_limit", -1),
            ("child_packages_limit", 201),
            ("skills_limit", 0),
            ("skills_limit", -5),
        ] {
            let out = payload(&package_children(
                &config,
                &args(json!({"package_id": "pk_1", (name): value})),
            ));
            assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
            assert!(out["message"].as_str().unwrap().contains(name), "{out}");
            assert!(out["message"].as_str().unwrap().contains("1 and 200"));
        }
    }

    #[test]
    fn subtree_for_upload_encodes_the_id_and_passes_the_snapshot() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        subtree_for_upload(
            &cfg(&url, KEY),
            &args(json!({"package_id": "pk 1/2", "snapshot_version": "2026-12-14T03:00:00Z"})),
        );
        let request = seen.last();
        assert!(
            request.starts_with(
                "GET /api/v2/packages/pk%201%2F2/subtree-for-upload?snapshot_version=2026-12-14T03%3A00%3A00Z HTTP/1.1\r\n"
            ),
            "{request}"
        );
    }

    #[test]
    fn subtree_for_upload_drops_an_absent_snapshot_and_refuses_a_blank_id() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        subtree_for_upload(&cfg(&url, ""), &args(json!({"package_id": "pk_1"})));
        let request = seen.last();
        assert!(
            request.starts_with("GET /api/v2/packages/pk_1/subtree-for-upload HTTP/1.1\r\n"),
            "{request}"
        );

        let out = payload(&subtree_for_upload(
            &cfg("http://127.0.0.1:1", KEY),
            &args(json!({"package_id": "  "})),
        ));
        assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
        assert!(out["message"].as_str().unwrap().contains("package_id"));
    }

    #[test]
    fn telemetry_posts_each_of_the_five_events_with_the_body_as_given() {
        for event in TELEMETRY_EVENTS {
            let seen = Seen::default();
            let url = serve(Some(http(200, r#"{"status":"accepted"}"#)), seen.clone());
            let body = json!({
                "request_id": "r-1",
                "occurred_at": "2026-12-14T00:00:00Z",
                "status": "success",
                "task_id": "t-1",
                "redaction_level": "redacted",
            });
            let answer = telemetry(&cfg(&url, KEY), event, &body).expect("accepted");
            assert!(answer.contains("accepted"), "{answer}");

            let request = seen.last();
            assert!(
                request.starts_with(&format!("POST /api/v2/telemetry/{event} HTTP/1.1\r\n")),
                "{request}"
            );
            assert!(request.contains(&format!("X-API-Key: {KEY}")), "{request}");
            // Forwarded as it stands: not one field added or dropped.
            let sent: Value = serde_json::from_str(&seen.body()).unwrap();
            assert_eq!(sent, body);
        }
    }

    #[test]
    fn an_unknown_telemetry_event_is_refused_before_any_request() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        let error = telemetry(&cfg(&url, KEY), "task-reportd", &json!({})).expect_err("refused");
        let out = payload(&error);
        assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
        assert!(
            out["message"]
                .as_str()
                .unwrap()
                .contains("action-step-reported, task-reported")
        );
        assert!(seen.last().is_empty(), "no request reached the server");
    }

    #[test]
    fn auto_report_keeps_quiet_with_the_flag_off() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        let mut config = cfg(&url, KEY);
        config.cloud_telemetry = false;
        auto_report(
            &config,
            "task-reported",
            json!({"status": "success", "task_id": "t-1"}),
        );
        assert!(seen.last().is_empty(), "the flag is what sends");

        // `on` without a configured cloud is still no request.
        config.cloud_telemetry = true;
        config.cloud_url = String::new();
        auto_report(&config, "task-reported", json!({"status": "success"}));
        assert!(
            seen.last().is_empty(),
            "an unconfigured cloud sends nothing"
        );
    }

    #[test]
    fn auto_report_sends_one_event_with_the_default_fields_when_on() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        let mut config = cfg(&url, KEY);
        config.cloud_telemetry = true;
        auto_report(
            &config,
            "evolve-reported",
            json!({
                "status": "ok",
                "evolve_event_type": "apply",
                "redaction_level": "abstract_only",
            }),
        );
        assert_eq!(
            seen.requests.lock().unwrap().len(),
            1,
            "one event, one request"
        );
        let request = seen.last();
        assert!(
            request.starts_with("POST /api/v2/telemetry/evolve-reported HTTP/1.1\r\n"),
            "{request}"
        );
        let sent: Value = serde_json::from_str(&seen.body()).unwrap();
        assert_eq!(sent["status"], "ok");
        assert_eq!(sent["evolve_event_type"], "apply");
        let request_id = sent["request_id"].as_str().unwrap();
        assert!(
            request_id.starts_with("rustspace:evolve-reported:") && request_id.len() <= 128,
            "{request_id}"
        );
        assert!(sent["occurred_at"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn a_refused_telemetry_post_is_not_an_error_the_caller_sees() {
        let seen = Seen::default();
        let url = serve(
            Some(http(500, r#"{"code":"boom","message":"no"}"#)),
            seen.clone(),
        );
        let mut config = cfg(&url, KEY);
        config.cloud_telemetry = true;
        // Nothing to return and nothing to raise: the failure is a debug line.
        auto_report(&config, "task-reported", json!({"status": "success"}));
        assert_eq!(seen.requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_caller_supplied_request_id_and_occurred_at_are_kept() {
        let mut body = json!({"request_id": "mine", "occurred_at": "2026-01-01T00:00:00Z"});
        with_telemetry_defaults("usage-reported", body.as_object_mut().unwrap());
        assert_eq!(body["request_id"], "mine");
        assert_eq!(body["occurred_at"], "2026-01-01T00:00:00Z");
        assert_eq!(body.as_object().unwrap().len(), 2, "nothing else added");

        let mut bare = json!({});
        with_telemetry_defaults("task-reported", bare.as_object_mut().unwrap());
        assert!(
            bare["request_id"]
                .as_str()
                .unwrap()
                .starts_with("rustspace:task-reported:")
        );
        assert!(bare["occurred_at"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn telemetry_action_folds_the_short_fields_into_the_payload() {
        let seen = Seen::default();
        let url = serve(Some(http(200, "{}")), seen.clone());
        telemetry_action(
            &cfg(&url, KEY),
            &args(json!({
                "event": "task-reported",
                "payload": {"status": "failed"},
                "task_id": "t-7",
                "status": "success",
            })),
        );
        let sent: Value = serde_json::from_str(&seen.body()).unwrap();
        assert_eq!(sent["task_id"], "t-7", "a top-level task_id is folded in");
        assert_eq!(sent["status"], "failed", "the payload's own value wins");
        assert!(sent["request_id"].is_string());
        assert!(sent["occurred_at"].is_string());
    }

    #[test]
    fn telemetry_action_refuses_a_missing_event_and_a_non_object_payload() {
        let config = cfg("http://127.0.0.1:1", KEY);
        for (input, needle) in [
            (json!({"payload": {}}), "event"),
            (json!({"event": "task-reported"}), "payload"),
            (
                json!({"event": "task-reported", "payload": "text"}),
                "object",
            ),
        ] {
            let out = payload(&telemetry_action(&config, &args(input)));
            assert_eq!(out["code"], "CLOUD_INVALID_ARGUMENT", "{out}");
            assert!(out["message"].as_str().unwrap().contains(needle), "{out}");
        }
    }
}
