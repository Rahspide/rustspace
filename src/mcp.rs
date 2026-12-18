//! MCP server on `streamable-http`, tool-compatible with OpenSpace.
//!
//! Tools that must stay identical on the wire:
//!   search_skills(query, limit) -> {"results":[{skill_id,name,description,source,score}],"count","source"}
//!   execute_task, fix_skill -> native, see `skills.rs`. The published input
//!   schema and the `{"result": string}` output schema stay as the fixture has
//!   them; both tools answer with a JSON payload in that text block.
//!
//! Two tools this build adds, so an agent never needs a filesystem path or the
//! dashboard to read a skill:
//!   get_skill(name) -> {"skill_id","name","description","path","category","body"}
//!   (exact name, case-insensitive fallback, body cut at 20 000 chars)
//!   list_skills(category?, limit=100, offset=0, include_inactive=false) ->
//!   {"items":[{name,description,category,is_active}],"count","total"}
//!
//! Plus `report_task_result(task_id, status, summary?, details?)`
//! -> {"status":"recorded","task_id","analyzed"[, "reason"]}: the caller's
//! completion signal for the `task_id` execute_task/fix_skill returned. It
//! writes the analysis row in the skill store, then runs `analysis::analyze`
//! (one model call, 60 s bound) and upgrades that row in place. `analyzed:false`
//! means the model or the parse failed; the raw row is kept either way.
//!
//! Tool names, descriptions and input/output schemas are taken verbatim from
//! `fixtures/tools-schema.json`, captured from the live server: hand-copying
//! pydantic's schema quirks (anyOf-null, defaults, titles) would drift, and the
//! fixture is the spec.
//!

use crate::analysis::{self, ReportOutcome};
use crate::config::{Config, env_var};
use crate::evolution;
use crate::index;
use crate::llm::{Chat, HttpChat};
use crate::model::SearchResponse;
use crate::search;
use crate::skills;
use crate::store::Store;
use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService,
    session::{SessionManager, local::LocalSessionManager},
};
use serde_json::Value;
use std::future::IntoFuture;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// `serve-mcp`: `/mcp` plus `/healthz`, bound to `cfg.mcp_addr`.
pub async fn serve(cfg: Config, db_path: PathBuf) -> Result<()> {
    let handler = Arc::new(Mcp {
        cfg: Arc::new(cfg.clone()),
        db_path: Arc::new(db_path),
    });
    let token = match env_var("MCP_TOKEN") {
        Some(token) if !token.is_empty() => Some(token),
        Some(_) => anyhow::bail!("RUSTSPACE_MCP_TOKEN must not be empty"),
        None => {
            tracing::warn!("RUSTSPACE_MCP_TOKEN is unset; MCP authentication is disabled");
            None
        }
    };
    let mut allowed_hosts = vec!["localhost".to_string(), "127.0.0.1".into(), "::1".into()];
    if let Some(extra) = env_var("MCP_ALLOWED_HOSTS") {
        allowed_hosts.extend(
            extra
                .split(',')
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(str::to_string),
        );
    }
    let listener = tokio::net::TcpListener::bind(&cfg.mcp_addr)
        .await
        .with_context(|| format!("bind {}", cfg.mcp_addr))?;
    let internal = if let Some(addr) = env_var("MCP_INTERNAL_ADDR") {
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .with_context(|| format!("bind {addr}"))?;
        tracing::info!("internal mcp on http://{addr}/mcp");
        Some(listener)
    } else {
        None
    };
    tracing::info!("mcp on http://{}/mcp", cfg.mcp_addr);
    // One session store for both listeners: a session is created on whichever
    // address the client reached first, and every request that follows may
    // arrive on either. Two managers would make each listener reject the
    // other's sessions.
    let sessions = Arc::new(LocalSessionManager::default());
    let app = mcp_router(
        handler.clone(),
        sessions.clone(),
        allowed_hosts.clone(),
        token,
    );
    if let Some(internal) = internal {
        let internal_app = mcp_router(handler, sessions, allowed_hosts, None);
        tokio::try_join!(
            axum::serve(listener, app).into_future(),
            axum::serve(internal, internal_app).into_future()
        )?;
    } else {
        axum::serve(listener, app).await?;
    }
    Ok(())
}

fn mcp_router(
    handler: Arc<Mcp>,
    sessions: Arc<LocalSessionManager>,
    allowed_hosts: Vec<String>,
    token: Option<String>,
) -> Router {
    let service: StreamableHttpService<Mcp, LocalSessionManager> = StreamableHttpService::new(
        move || Ok((*handler).clone()),
        sessions.clone(),
        StreamableHttpServerConfig::default().with_allowed_hosts(allowed_hosts),
    );
    let mut mcp =
        Router::new()
            .route_service("/mcp", service)
            .layer(middleware::from_fn_with_state(
                sessions,
                reject_unknown_session,
            ));
    if let Some(token) = token {
        mcp = mcp.layer(middleware::from_fn_with_state(
            Arc::new(token),
            require_bearer,
        ));
    }
    mcp.route("/healthz", get(healthz))
}

/// An `Mcp-Session-Id` this process does not know (expired, or from a restarted
/// server) gets 404 from rmcp with a plain-text body, which a JSON-RPC client
/// reads as "no answer". Keep the 404 the MCP spec asks for and put a JSON-RPC
/// error, echoing the caller's id, in the body.
///
/// ponytail: a known session costs one extra header read; an unknown one costs
/// reading the request body, capped at 4 MiB. Lift the cap if a tool ever takes
/// a larger payload.
async fn reject_unknown_session(
    State(sessions): State<Arc<LocalSessionManager>>,
    request: Request,
    next: Next,
) -> Response {
    // rmcp reads the id before touching the body, so a request without one is
    // never rejected here.
    let Some(session_id) = request
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
    else {
        return next.run(request).await;
    };
    if matches!(
        sessions.has_session(&Arc::from(session_id.as_str())).await,
        Ok(true)
    ) {
        return next.run(request).await;
    }
    let id = axum::body::to_bytes(request.into_body(), 4 * 1024 * 1024)
        .await
        .ok()
        .and_then(|body| serde_json::from_slice::<Value>(&body).ok())
        .and_then(|body| body.get("id").cloned())
        .unwrap_or(Value::Null);
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32000,
                "message": format!(
                    "Session not found: {session_id} is unknown to this server. \
                     Send initialize without Mcp-Session-Id to start a new session."
                ),
            },
        })),
    )
        .into_response()
}

async fn require_bearer(
    State(token): State<Arc<String>>,
    request: Request,
    next: Next,
) -> Response {
    let supplied = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let valid = supplied.is_some_and(|supplied| {
        let expected = token.as_bytes();
        let supplied = supplied.as_bytes();
        if expected.len() != supplied.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&a, &b) in expected.iter().zip(supplied) {
            diff |= std::hint::black_box(a ^ b);
        }
        diff == 0
    });
    if valid {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response()
    }
}

async fn healthz() -> Json<Value> {
    Json(serde_json::json!({"status": "ok"}))
}

#[derive(Clone)]
pub(crate) struct Mcp {
    pub(crate) cfg: Arc<Config>,
    pub(crate) db_path: Arc<PathBuf>,
}

/// The four OpenSpace tools exactly as the live server lists them, plus the two
/// index-reading tools this build adds.
fn tools() -> &'static [Tool] {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        let golden: Value = serde_json::from_str(include_str!("../fixtures/tools-schema.json"))
            .expect("fixtures/tools-schema.json is valid JSON");
        let entries = golden["tools"]
            .as_array()
            .expect("tools-schema.json has a tools array");
        let mut tools: Vec<Tool> = entries
            .iter()
            .map(|t| {
                let schema = t["inputSchema"].as_object().cloned().unwrap_or_default();
                let mut tool = Tool::new(
                    t["name"].as_str().expect("tool name").to_string(),
                    t["description"].as_str().unwrap_or_default().to_string(),
                    Arc::new(schema),
                );
                if let Some(out) = t["outputSchema"].as_object() {
                    tool = tool.with_raw_output_schema(Arc::new(out.clone()));
                }
                tool
            })
            .collect();
        tools.push(new_tool(
            "get_skill",
            "Read one skill by name: metadata plus the SKILL.md body, so the \
             caller never needs the file path. Exact name first, then a \
             case-insensitive match. Body is cut at 20 000 characters.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Skill name as returned by search_skills or list_skills."
                    }
                },
                "required": ["name"]
            }),
        ));
        tools.push(new_tool(
            "list_skills",
            "List indexed skills, newest index state, paginated: name, \
             description, category and active flag. Only active and enabled \
             skills unless include_inactive is true.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "category": {
                        "type": "string",
                        "description": "Only skills in this category."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum items to return. Default 100."
                    },
                    "offset": {
                        "type": "integer",
                        "description": "Items to skip, for paging. Default 0."
                    },
                    "include_inactive": {
                        "type": "boolean",
                        "description": "Also return skills with is_active=0 or enabled=0."
                    }
                }
            }),
        ));
        tools
    })
}

fn new_tool(name: &str, description: &str, schema: Value) -> Tool {
    let schema = schema.as_object().cloned().unwrap_or_default();
    Tool::new(name.to_string(), description.to_string(), Arc::new(schema))
}

impl ServerHandler for Mcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
                .with_title("RustSpace"),
        )
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, rmcp::ErrorData>> + Send + '_ {
        std::future::ready(Ok(ListToolsResult::with_all_items(tools().to_vec())))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, rmcp::ErrorData> {
        let args = request.arguments.unwrap_or_default();
        let text = self.dispatch(request.name.as_ref(), &args).await;
        // Every tool answers with one text block and isError=false, like the
        // live server: failures are payloads, not protocol errors.
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into())
    }
}

impl Mcp {
    pub(crate) async fn dispatch(&self, tool: &str, args: &JsonObject) -> String {
        match tool {
            "search_skills" => self.search_skills(args).await,
            "execute_task" => {
                // Index lookup, search and the recording write all block; the
                // async workers are not the place for any of them.
                let cfg = Arc::clone(&self.cfg);
                let db_path = Arc::clone(&self.db_path);
                let args = args.to_owned();
                let run = move || {
                    let result = skills::execute_task(&cfg, &db_path, &args);
                    let parsed: Value = serde_json::from_str(&result).unwrap_or_default();
                    let query = args.get("task").and_then(Value::as_str).unwrap_or("");
                    let id = parsed
                        .get("task_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| crate::trajectory::new_task_id(query));
                    crate::recording::start(&cfg, &id, query, &parsed);
                    result
                };
                match tokio::task::spawn_blocking(run).await {
                    Ok(result) => result,
                    Err(error) => error_json(&format!("execute_task join: {error}")),
                }
            }
            "fix_skill" => skills::fix_skill(&self.cfg, &self.db_path, args).await,
            "get_skill" => self.get_skill(args).await,
            "list_skills" => self.list_skills(args).await,
            "report_task_result" => self.report_task_result(args).await,
            other => error_json(&format!("unknown tool '{other}'")),
        }
    }

    /// Index reads block on SQLite; keep them off the async workers, the way
    /// `execute_task` does. `read` builds the payload, `tool` names it in the
    /// join error.
    async fn on_index(
        &self,
        args: &JsonObject,
        tool: &'static str,
        read: fn(&rusqlite::Connection, &JsonObject) -> String,
    ) -> String {
        let db_path = Arc::clone(&self.db_path);
        let args = args.to_owned();
        let run = move || match index::open(&db_path) {
            Ok(conn) => read(&conn, &args),
            Err(e) => error_json(&format!("index unavailable: {e:#}")),
        };
        match tokio::task::spawn_blocking(run).await {
            Ok(text) => text,
            Err(error) => error_json(&format!("{tool} join: {error}")),
        }
    }

    async fn get_skill(&self, args: &JsonObject) -> String {
        self.on_index(args, "get_skill", get_skill).await
    }

    async fn list_skills(&self, args: &JsonObject) -> String {
        self.on_index(args, "list_skills", list_skills).await
    }

    /// Ninth tool: the caller's completion signal. Writes into the OpenSpace
    /// store only; the index is untouched.
    async fn report_task_result(&self, args: &JsonObject) -> String {
        let Some(task_id) = args
            .get("task_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
        else {
            return error_json("task_id is required");
        };
        let completed = match args.get("status").and_then(Value::as_str) {
            Some("success") => true,
            Some("failed") => false,
            _ => return error_json("status must be 'success' or 'failed'"),
        };
        let summary = args
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let details = args
            .get("details")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let cfg = Arc::clone(&self.cfg);
        // Store writes, the analyzer (one model call, 60 s bound) and the
        // intake all block on SQLite or a socket: keep them off the async
        // workers, the way `fix_skill` does.
        let run = move || record_report(&cfg, &task_id, completed, &summary, details.as_deref());
        match tokio::task::spawn_blocking(run).await {
            Ok(text) => text,
            Err(error) => error_json(&format!("report_task_result join: {error}")),
        }
    }

    /// `search_skills` payload. The caller's `limit` is capped at
    /// [`search::MAX_LIMIT`] before it can size an allocation, then the index
    /// open and the search run on a blocking worker: both are synchronous
    /// SQLite, and the search also waits on the embedding socket.
    async fn search_skills(&self, args: &JsonObject) -> String {
        let Some(query) = args.get("query").and_then(Value::as_str) else {
            return error_json("query is required");
        };
        let query = query.to_string();
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .min(search::MAX_LIMIT as u64) as usize;
        let cfg = Arc::clone(&self.cfg);
        let db_path = Arc::clone(&self.db_path);
        let run = move || match index::open(&db_path) {
            Ok(conn) => match search::search(&cfg, &conn, &query, limit) {
                Ok(mut hits) => {
                    crate::trust::attach_trust(cfg.legacy_store.as_deref(), &mut hits);
                    serde_json::to_string(&SearchResponse::new(hits))
                        .unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
                }
                Err(e) => error_json(&format!("search failed: {e:#}")),
            },
            Err(e) => error_json(&format!("index unavailable: {e:#}")),
        };
        match tokio::task::spawn_blocking(run).await {
            Ok(text) => text,
            Err(error) => error_json(&format!("search_skills join: {error}")),
        }
    }
}

/// `report_task_result` body, run on a blocking worker.
fn record_report(
    cfg: &Config,
    task_id: &str,
    completed: bool,
    summary: &str,
    details: Option<&str>,
) -> String {
    let store = Store::new(cfg.legacy_store.clone()).with_index(cfg.index_db.clone());

    #[derive(serde::Serialize)]
    struct Recorded<'a> {
        status: &'static str,
        task_id: &'a str,
        analyzed: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<&'a str>,
    }
    #[derive(serde::Serialize)]
    struct Failed<'a> {
        error: &'a str,
        status: &'static str,
    }

    let outcome = match analysis::report_result(&store, task_id, completed, summary, details) {
        Ok(outcome) => outcome,
        Err(error) => {
            return serde_json::to_string(&Failed {
                error: &error,
                status: "error",
            })
            .unwrap_or_else(|e| error_json(&format!("serialize: {e}")));
        }
    };
    if outcome == ReportOutcome::UnknownTask {
        return serde_json::to_string(&Failed {
            error: &format!("unknown task_id: {task_id}"),
            status: "error",
        })
        .unwrap_or_else(|e| error_json(&format!("serialize: {e}")));
    }

    // The analyzer runs here, synchronously: the caller's report is the
    // signal, and its answer says whether the row was upgraded. A report
    // that already carries a final row only skips the model.
    let chat: Arc<dyn Chat> = Arc::new(HttpChat::effective(cfg));
    let analyzed = analysis::analyze(&store, &chat, task_id);
    if !analyzed.analyzed {
        tracing::warn!(
            "report_task_result {task_id}: not analyzed: {}",
            analyzed.reason.as_deref().unwrap_or("no reason given")
        );
    }
    crate::recording::finish(cfg, task_id, completed, summary, analyzed.analyzed);
    // The row upgrade is the intake signal: a row that now carries
    // suggestions immediately becomes a trigger job, a packet and a
    // candidate. Best effort — a failure here never fails the report.
    if analyzed.analyzed && analyzed.suggestions > 0 {
        let evidence = Store::new(Some(cfg.evidence_db.clone()));
        let report = evolution::drain_task(&store, &evidence, task_id);
        tracing::info!(
            "evolution intake {task_id}: candidates={} merged={} rejected={} skipped={}",
            report.candidates,
            report.merged,
            report.rejected,
            report.skipped
        );
    }
    serde_json::to_string(&Recorded {
        status: "recorded",
        task_id,
        analyzed: analyzed.analyzed,
        reason: analyzed.reason.as_deref(),
    })
    .unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
}

/// `get_skill` payload. Field order here is the wire order.
#[derive(serde::Serialize)]
struct SkillPayload {
    skill_id: String,
    name: String,
    description: String,
    path: String,
    category: String,
    body: String,
}

/// One row of `list_skills`.
#[derive(serde::Serialize)]
struct SkillItem {
    name: String,
    description: String,
    category: String,
    is_active: bool,
}

#[derive(serde::Serialize)]
struct SkillList {
    items: Vec<SkillItem>,
    count: usize,
    total: i64,
}

/// Body characters `get_skill` returns; the rest of a long SKILL.md stays in
/// the index and on disk.
const BODY_LIMIT: usize = 20_000;

const SKILL_COLUMNS: &str = "skill_id, name, description, path, category, body";

fn get_skill(conn: &rusqlite::Connection, args: &JsonObject) -> String {
    let Some(name) = args.get("name").and_then(Value::as_str) else {
        return error_json("name is required");
    };
    let lookup = |sql: &str| -> rusqlite::Result<SkillPayload> {
        conn.query_row(sql, rusqlite::params![name], |r| {
            let body: String = r.get(5)?;
            Ok(SkillPayload {
                skill_id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                path: r.get(3)?,
                category: r.get(4)?,
                body: body.chars().take(BODY_LIMIT).collect(),
            })
        })
    };
    // Exact match first, then case-insensitive: two skills may differ only by
    // case, and the exact one is what the caller named.
    let found = match lookup(&format!(
        "SELECT {SKILL_COLUMNS} FROM docs WHERE name = ?1 LIMIT 1"
    )) {
        Ok(p) => Ok(p),
        Err(rusqlite::Error::QueryReturnedNoRows) => lookup(&format!(
            "SELECT {SKILL_COLUMNS} FROM docs WHERE name = ?1 COLLATE NOCASE LIMIT 1"
        )),
        Err(e) => Err(e),
    };
    match found {
        Ok(payload) => serde_json::to_string(&payload)
            .unwrap_or_else(|e| error_json(&format!("serialize: {e}"))),
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            error_json(&format!("skill not found: {name}"))
        }
        Err(e) => error_json(&format!("lookup failed: {e}")),
    }
}

fn list_skills(conn: &rusqlite::Connection, args: &JsonObject) -> String {
    let category = args.get("category").and_then(Value::as_str);
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100);
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let include_inactive = args
        .get("include_inactive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let filter = "WHERE (?1 = 1 OR (is_active = 1 AND enabled = 1))
                    AND (?2 IS NULL OR category = ?2)";
    let total: rusqlite::Result<i64> = conn.query_row(
        &format!("SELECT count(*) FROM docs {filter}"),
        rusqlite::params![i64::from(include_inactive), category],
        |r| r.get(0),
    );
    let total = match total {
        Ok(total) => total,
        Err(e) => return error_json(&format!("count failed: {e}")),
    };
    let mut stmt = match conn.prepare(&format!(
        "SELECT name, description, category, is_active FROM docs {filter}
         ORDER BY name LIMIT ?3 OFFSET ?4"
    )) {
        Ok(stmt) => stmt,
        Err(e) => return error_json(&format!("query failed: {e}")),
    };
    let rows = stmt.query_map(
        rusqlite::params![
            i64::from(include_inactive),
            category,
            limit.min(i64::MAX as u64) as i64,
            offset.min(i64::MAX as u64) as i64
        ],
        |r| {
            Ok(SkillItem {
                name: r.get(0)?,
                description: r.get(1)?,
                category: r.get(2)?,
                is_active: r.get(3)?,
            })
        },
    );
    let items: Vec<SkillItem> = match rows.and_then(|rows| rows.collect()) {
        Ok(items) => items,
        Err(e) => return error_json(&format!("list failed: {e}")),
    };
    serde_json::to_string(&SkillList {
        count: items.len(),
        total,
        items,
    })
    .unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
}

pub(crate) fn error_json(message: &str) -> String {
    format!("{{\"error\": {}}}", json_string(message))
}

pub(crate) fn status_error(message: &str) -> String {
    format!(
        "{{\"error\": {}, \"status\": \"error\"}}",
        json_string(message)
    )
}

fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"unprintable\"".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
    pub(super) const LIST: &str = r#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{}}"#;

    #[tokio::test]
    async fn external_auth_and_internal_listener() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn request(
            addr: std::net::SocketAddr,
            path: &str,
            auth: Option<&str>,
            session: Option<&str>,
            body: &str,
        ) -> String {
            let (method, body) = if path == "/healthz" {
                ("GET", "")
            } else {
                ("POST", body)
            };
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let authorization = auth
                .map(|value| format!("Authorization: {value}\r\n"))
                .unwrap_or_default();
            let session = session
                .map(|value| format!("mcp-session-id: {value}\r\n"))
                .unwrap_or_default();
            let request = format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\n{authorization}{session}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            response
        }

        let handler = Arc::new(Mcp {
            cfg: Arc::new(Config::from_env()),
            db_path: Arc::new(PathBuf::from("unused")),
        });
        let hosts = vec!["localhost".to_string()];
        let external = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let external_addr = external.local_addr().unwrap();
        let internal = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let internal_addr = internal.local_addr().unwrap();
        // Both listeners share one session store, exactly as `serve` wires them.
        let sessions = Arc::new(LocalSessionManager::default());
        let external_app = mcp_router(
            handler.clone(),
            sessions.clone(),
            hosts.clone(),
            Some("test-token".into()),
        );
        let internal_app = mcp_router(handler, sessions, hosts, None);
        let external_task =
            tokio::spawn(async move { axum::serve(external, external_app).await.unwrap() });
        let internal_task =
            tokio::spawn(async move { axum::serve(internal, internal_app).await.unwrap() });
        let missing = request(external_addr, "/mcp", None, None, INIT).await;
        assert!(missing.starts_with("HTTP/1.1 401"), "{missing}");
        assert!(
            missing
                .to_ascii_lowercase()
                .contains("www-authenticate: bearer")
        );
        assert!(
            request(external_addr, "/mcp", Some("Bearer wrong"), None, INIT)
                .await
                .starts_with("HTTP/1.1 401")
        );
        assert!(
            request(external_addr, "/mcp", Some("Bearer test-token"), None, INIT)
                .await
                .starts_with("HTTP/1.1 200")
        );
        assert!(
            request(external_addr, "/healthz", None, None, INIT)
                .await
                .starts_with("HTTP/1.1 200")
        );
        // A session started without a token on loopback is served on the LAN
        // listener with one: one server, two addresses.
        let started = request(internal_addr, "/mcp", None, None, INIT).await;
        assert!(started.starts_with("HTTP/1.1 200"), "{started}");
        let session_id = started
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .starts_with("mcp-session-id:")
                    .then(|| line.split_once(':').unwrap().1.trim().to_owned())
            })
            .unwrap_or_else(|| panic!("no session id in {started}"));
        let listed = request(
            external_addr,
            "/mcp",
            Some("Bearer test-token"),
            Some(&session_id),
            LIST,
        )
        .await;
        assert!(listed.starts_with("HTTP/1.1 200"), "{listed}");
        assert!(listed.contains("search_skills"), "{listed}");
        external_task.abort();
        internal_task.abort();
    }

    fn enabled_tools() -> Value {
        serde_json::from_str(include_str!("../fixtures/tools-schema.json")).unwrap()
    }

    fn args(value: Value) -> JsonObject {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn tool_names_and_input_properties_match_the_fixture() {
        let fixture = enabled_tools();
        let mut expected: Vec<(String, Vec<String>)> = fixture["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                let mut props: Vec<String> = t["inputSchema"]["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .cloned()
                    .collect();
                props.sort();
                (t["name"].as_str().unwrap().to_string(), props)
            })
            .collect();
        expected.sort();
        assert_eq!(expected.len(), 4);

        // The fixture tools must still be listed byte-for-byte; the two
        // index-reading tools are the only additions.
        let added = ["get_skill", "list_skills"];
        let mut actual: Vec<(String, Vec<String>)> = tools()
            .iter()
            .filter(|t| !added.contains(&t.name.as_ref()))
            .map(|t| {
                let mut props: Vec<String> = t.input_schema["properties"]
                    .as_object()
                    .map(|p| p.keys().cloned().collect())
                    .unwrap_or_default();
                props.sort();
                (t.name.to_string(), props)
            })
            .collect();
        actual.sort();
        assert_eq!(actual, expected);

        let names: Vec<&str> = tools().iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names.len(), 6);
        for tool in added {
            assert!(names.contains(&tool), "{tool} missing from tools/list");
        }
    }

    fn index_with(skills: &[(&str, &str, &str, &str, i64, i64)]) -> rusqlite::Connection {
        // (skill_id, name, description, category, is_active, enabled)
        let conn = index::open(std::path::Path::new(":memory:")).unwrap();
        for (id, name, description, category, is_active, enabled) in skills {
            conn.execute(
                "INSERT INTO docs (skill_id, name, description, path, category, content_hash,
                     body, is_active, enabled)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'x', ?6, ?7, ?8)",
                rusqlite::params![
                    id,
                    name,
                    description,
                    format!("/skills/{id}/SKILL.md"),
                    category,
                    format!("{name} body"),
                    is_active,
                    enabled
                ],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn get_skill_returns_metadata_and_body() {
        let conn = index_with(&[("alpha", "alpha", "first skill", "workflow", 1, 1)]);
        let payload: Value = serde_json::from_str(&get_skill(
            &conn,
            &args(serde_json::json!({"name": "alpha"})),
        ))
        .unwrap();
        assert_eq!(payload["skill_id"], "alpha");
        assert_eq!(payload["path"], "/skills/alpha/SKILL.md");
        assert_eq!(payload["category"], "workflow");
        assert_eq!(payload["body"], "alpha body");
        assert_eq!(
            get_skill(&conn, &args(serde_json::json!({"name": "nope"}))),
            "{\"error\": \"skill not found: nope\"}"
        );
    }

    #[test]
    fn get_skill_falls_back_to_case_insensitive_and_truncates() {
        let conn = index_with(&[("beta", "Beta", "second skill", "", 1, 1)]);
        let payload: Value = serde_json::from_str(&get_skill(
            &conn,
            &args(serde_json::json!({"name": "beta"})),
        ))
        .unwrap();
        assert_eq!(payload["name"], "Beta");

        let long = "ж".repeat(BODY_LIMIT + 5);
        conn.execute("UPDATE docs SET body = ?1 WHERE skill_id = 'beta'", [&long])
            .unwrap();
        let payload: Value = serde_json::from_str(&get_skill(
            &conn,
            &args(serde_json::json!({"name": "beta"})),
        ))
        .unwrap();
        assert_eq!(
            payload["body"].as_str().unwrap().chars().count(),
            BODY_LIMIT
        );
    }

    #[test]
    fn list_skills_filters_and_pages() {
        let conn = index_with(&[
            ("a", "a", "one", "workflow", 1, 1),
            ("b", "b", "two", "workflow", 1, 1),
            ("c", "c", "three", "tool_guide", 1, 1),
            ("d", "d", "off", "workflow", 0, 1),
            ("e", "e", "disabled", "workflow", 1, 0),
        ]);
        let all: Value =
            serde_json::from_str(&list_skills(&conn, &args(serde_json::json!({})))).unwrap();
        assert_eq!(all["count"], 3);
        assert_eq!(all["total"], 3);

        let inactive: Value = serde_json::from_str(&list_skills(
            &conn,
            &args(serde_json::json!({"include_inactive": true})),
        ))
        .unwrap();
        assert_eq!(inactive["total"], 5);

        let page: Value = serde_json::from_str(&list_skills(
            &conn,
            &args(serde_json::json!({"category": "workflow", "limit": 1, "offset": 1})),
        ))
        .unwrap();
        assert_eq!(page["count"], 1);
        assert_eq!(page["total"], 2);
        assert_eq!(page["items"][0]["name"], "b");
        assert_eq!(page["items"][0]["is_active"], true);
    }
}

#[cfg(test)]
mod session_tests {
    use super::tests::{INIT, LIST};
    use super::*;
    use axum::body::Body;
    use std::path::PathBuf;
    use tower::ServiceExt;

    /// One listener as `serve-mcp` builds it. `Config::from_env` is enough: the
    /// two methods under test never reach the store.
    fn listener(sessions: &Arc<LocalSessionManager>) -> Router {
        let cfg = Config::from_env();
        let handler = Arc::new(Mcp {
            cfg: Arc::new(cfg),
            db_path: Arc::new(PathBuf::from("/nonexistent/index.db")),
        });
        mcp_router(
            handler,
            sessions.clone(),
            vec!["127.0.0.1".into(), "192.168.1.134".into()],
            None,
        )
    }

    fn post(session: Option<&str>, body: &str) -> Request {
        let mut request = Request::post("/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            // rmcp validates these once a session exists (2025-06-18 spec).
            .header("mcp-protocol-version", "2025-03-26")
            // `oneshot` bypasses hyper, so the Host rmcp validates must be set.
            .header(header::HOST, "127.0.0.1");
        if let Some(session) = session {
            request = request.header("mcp-session-id", session);
        }
        request.body(Body::from(body.to_owned())).unwrap()
    }

    async fn body_bytes(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec()
    }

    /// The half of the flow every other test leans on: `initialize` hands out a
    /// session id, and the next call on that id is served.
    async fn start_session(app: &Router) -> String {
        let response = app.clone().oneshot(post(None, INIT)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let id = response.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_owned();
        drop(response);
        id
    }

    #[tokio::test]
    async fn unknown_session_answers_with_a_jsonrpc_error() {
        let app = listener(&Arc::new(LocalSessionManager::default()));
        let response = app
            .oneshot(post(Some("unknown-session"), LIST))
            .await
            .unwrap();
        // 404 is what the MCP spec asks for; the body must still be JSON-RPC.
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let body = body_bytes(response).await;
        assert!(!body.is_empty(), "an unknown session must not answer empty");
        let json: Value = serde_json::from_slice(&body).expect("JSON-RPC body");
        assert_eq!(json["jsonrpc"], "2.0");
        assert_eq!(json["id"], 7);
        assert_eq!(json["error"]["code"], -32000);
        assert!(
            json["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Session not found"),
        );
    }

    #[tokio::test]
    async fn session_started_on_the_loopback_listener_serves_the_lan_listener() {
        let sessions = Arc::new(LocalSessionManager::default());
        let (loopback, lan) = (listener(&sessions), listener(&sessions));
        let id = start_session(&loopback).await;

        let response = lan.oneshot(post(Some(&id), LIST)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_bytes(response).await;
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("search_skills"), "tools/list: {body}");
    }

    #[tokio::test]
    async fn session_started_on_the_lan_listener_serves_the_loopback_listener() {
        let sessions = Arc::new(LocalSessionManager::default());
        let (loopback, lan) = (listener(&sessions), listener(&sessions));
        let id = start_session(&lan).await;

        let response = loopback.oneshot(post(Some(&id), LIST)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn initialize_then_tools_list_through_one_listener() {
        let app = listener(&Arc::new(LocalSessionManager::default()));
        let id = start_session(&app).await;

        let response = app.oneshot(post(Some(&id), LIST)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = String::from_utf8_lossy(&body_bytes(response).await).into_owned();
        assert!(body.contains("execute_task"), "tools/list: {body}");
    }

    #[tokio::test]
    async fn search_skills_payload_includes_trust_fields() {
        let dir = std::env::temp_dir().join(crate::store::mint_id("mcp_search_trust", "route"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let db = dir.join("index.db");
        {
            let conn = crate::index::open(&db).unwrap();
            for (id, name, desc) in [
                ("alpha", "alpha", "demo alpha"),
                ("beta", "beta", "demo beta"),
            ] {
                conn.execute(
                    "INSERT INTO docs (skill_id, name, description, path, content_hash, body)
                     VALUES (?1, ?2, ?3, ?4, 'hash', 'demo body')",
                    rusqlite::params![id, name, desc, format!("/{id}")],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO docs_fts (skill_id, name, description, category)
                     VALUES (?1, ?2, ?2, '')",
                    rusqlite::params![id, name],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO docs_body_fts (skill_id, body) VALUES (?1, 'demo body')",
                    [id],
                )
                .unwrap();
            }
        }
        {
            let conn = rusqlite::Connection::open(&legacy).unwrap();
            conn.execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES ('alpha', 'alpha', '/alpha', 'trusted', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO skill_trust_observations
                     (skill_id, observation_id, task_id, outcome, source, created_at)
                 VALUES ('alpha', 'task:a', 'task:a', 'success', 'task_result',
                         '2026-12-06T00:00:00')",
                [],
            )
            .unwrap();
        }
        let mut cfg = Config::from_env();
        cfg.embed_url.clear();
        cfg.legacy_store = Some(legacy);
        let mcp = Mcp {
            cfg: Arc::new(cfg),
            db_path: Arc::new(db),
        };
        let raw = mcp
            .dispatch(
                "search_skills",
                serde_json::json!({"query": "demo"}).as_object().unwrap(),
            )
            .await;
        let body: Value = serde_json::from_str(&raw).unwrap();
        let results = body["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{body}");
        let alpha = results.iter().find(|r| r["skill_id"] == "alpha").unwrap();
        assert_eq!(alpha["trust_state"], "trusted");
        assert_eq!(alpha["trust_successes"], 1);
        assert_eq!(alpha["trust_failures"], 0);
        let beta = results.iter().find(|r| r["skill_id"] == "beta").unwrap();
        assert!(beta["trust_state"].is_null(), "{beta}");
        assert!(beta["trust_successes"].is_null(), "{beta}");
        assert!(beta["trust_failures"].is_null(), "{beta}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
