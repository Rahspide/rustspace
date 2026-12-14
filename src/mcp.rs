//! MCP server on `streamable-http`, tool-compatible with OpenSpace.
//!
//! Tools that must stay identical on the wire:
//!   search_skills(query, limit) -> {"results":[{skill_id,name,description,source,score}],"count","source"}
//!   cloud_auth_flow, cloud_browse_skills, upload_skill -> OpenSpace cloud v2
//!   for the twenty actions `cloud_status` lists: `verify_agent_key` (`GET
//!   /smoke`), `recall` (`POST /recall/search`), `pull_projection` (`POST
//!   /packages/pull`), `search_skills` (`POST /skills/search`),
//!   `fetch_skill_detail` (`GET /skills/{id}`), `import_skill` /
//!   `import_package_bundle` (zip bundles, unpacked under `target_dir`) and
//!   `upload_skill` (`POST /skills/upload`), see `cloud.rs`; plus the package
//!   tree reads `package_root` (`GET /packages/root`), `package_children` (`GET
//!   /packages/{id}/children`), `domain_index` (`GET /packages/domain-index`)
//!   and the upload-placement read `subtree_for_upload` (`GET
//!   /packages/{id}/subtree-for-upload`) — and the account and agent-key
//!   actions over `/api/v2/auth/*` and `/api/v1/*`: `register_user`,
//!   `login_user`, `bootstrap_agent_key`, `list_agents`, `create_agent`,
//!   `rotate_agent_key`, `auth_me`. Each is one request; the one-time `api_key`
//!   that bootstrap, create and rotate answer with is shown once by contract,
//!   so the caller stores it.
//!   Telemetry is the tenth tool, `cloud_telemetry(event, payload?, task_id?,
//!   status?)` -> the server's answer (`POST /telemetry/{event}` for the five
//!   event stems; the body goes out as built, with `request_id` and
//!   `occurred_at` added when absent). The original sends telemetry itself and
//!   has no such tool, so this one is an addition. With
//!   `RUSTSPACE_CLOUD_TELEMETRY=on` this build also sends `task-reported` after
//!   `report_task_result` and `evolve-reported` after each `evolve --apply`
//!   run; off by default. The task-trace artifact upload (`POST
//!   /telemetry/task-trace-artifacts`) is the one block left unported.
//!   Those unported paths report the configuration instead of calling out (see
//!   `cloud_unavailable`).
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
//! Plus a ninth tool, `report_task_result(task_id, status, summary?, details?)`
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
use crate::cloud;
use crate::config::{CloudMode, Config, env_var};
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
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use serde_json::Value;
use std::future::IntoFuture;
use std::path::{Path, PathBuf};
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
    let app = mcp_router(handler.clone(), allowed_hosts.clone(), token);
    if let Some(internal) = internal {
        let internal_app = mcp_router(handler, allowed_hosts, None);
        tokio::try_join!(
            axum::serve(listener, app).into_future(),
            axum::serve(internal, internal_app).into_future()
        )?;
    } else {
        axum::serve(listener, app).await?;
    }
    Ok(())
}

fn mcp_router(handler: Arc<Mcp>, allowed_hosts: Vec<String>, token: Option<String>) -> Router {
    let service: StreamableHttpService<Mcp, LocalSessionManager> = StreamableHttpService::new(
        move || Ok((*handler).clone()),
        Default::default(),
        StreamableHttpServerConfig::default().with_allowed_hosts(allowed_hosts),
    );
    let mut mcp = Router::new().route_service("/mcp", service);
    if let Some(token) = token {
        mcp = mcp.layer(middleware::from_fn_with_state(
            Arc::new(token),
            require_bearer,
        ));
    }
    mcp.route("/healthz", get(healthz))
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

/// The six OpenSpace tools exactly as the live server lists them, plus the two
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
        tools.push(new_tool(
            "cloud_telemetry",
            "Send one cloud telemetry event: action-step-reported, \
             task-reported, skill-use-reported, evolve-reported or \
             usage-reported. The payload object goes out as built; request_id \
             and occurred_at are added when absent.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "event": {
                        "type": "string",
                        "description": "Event stem, for example task-reported."
                    },
                    "payload": {
                        "type": "object",
                        "description": "Event body, forwarded as it stands."
                    },
                    "task_id": {
                        "type": "string",
                        "description": "Folded into the body when the payload has no task_id."
                    },
                    "status": {
                        "type": "string",
                        "description": "Folded into the body when the payload has no status."
                    }
                },
                "required": ["event", "payload"]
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
    /// A cloud call blocks up to 30 s on a socket, so it runs on the blocking
    /// pool like the store work does, never on an async worker.
    async fn offload(
        &self,
        tool: &'static str,
        args: &JsonObject,
        run: fn(&Config, &JsonObject) -> String,
    ) -> String {
        let cfg = Arc::clone(&self.cfg);
        let args = args.to_owned();
        match tokio::task::spawn_blocking(move || run(&cfg, &args)).await {
            Ok(text) => text,
            Err(error) => error_json(&format!("{tool} join: {error}")),
        }
    }

    pub(crate) async fn dispatch(&self, tool: &str, args: &JsonObject) -> String {
        match tool {
            "search_skills" => self.search_skills(args).await,
            "cloud_auth_flow" => self.offload("cloud_auth_flow", args, cloud_auth_flow).await,
            "cloud_browse_skills" => {
                self.offload("cloud_browse_skills", args, cloud_browse_skills)
                    .await
            }
            "cloud_telemetry" => self.offload("cloud_telemetry", args, cloud_telemetry).await,
            "upload_skill" => upload_skill(&self.cfg, args),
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
    /// `execute_task` does.
    async fn get_skill(&self, args: &JsonObject) -> String {
        let db_path = Arc::clone(&self.db_path);
        let args = args.to_owned();
        let run = move || match index::open(&db_path) {
            Ok(conn) => get_skill(&conn, &args),
            Err(e) => error_json(&format!("index unavailable: {e:#}")),
        };
        match tokio::task::spawn_blocking(run).await {
            Ok(text) => text,
            Err(error) => error_json(&format!("get_skill join: {error}")),
        }
    }

    async fn list_skills(&self, args: &JsonObject) -> String {
        let db_path = Arc::clone(&self.db_path);
        let args = args.to_owned();
        let run = move || match index::open(&db_path) {
            Ok(conn) => list_skills(&conn, &args),
            Err(e) => error_json(&format!("index unavailable: {e:#}")),
        };
        match tokio::task::spawn_blocking(run).await {
            Ok(text) => text,
            Err(error) => error_json(&format!("list_skills join: {error}")),
        }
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
                Ok(hits) => serde_json::to_string(&SearchResponse::new(hits))
                    .unwrap_or_else(|e| error_json(&format!("serialize: {e}"))),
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
    let chat: Arc<dyn Chat> = Arc::new(HttpChat::new(cfg));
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
    let answer = serde_json::to_string(&Recorded {
        status: "recorded",
        task_id,
        analyzed: analyzed.analyzed,
        reason: analyzed.reason.as_deref(),
    })
    .unwrap_or_else(|e| error_json(&format!("serialize: {e}")));
    // With `RUSTSPACE_CLOUD_TELEMETRY=on` the report is also the telemetry
    // signal: the original sends `task-reported` itself, this build only does
    // it when asked. A failed send never changes the answer above.
    cloud::auto_report(
        cfg,
        "task-reported",
        serde_json::json!({
            "status": if completed { "success" } else { "failed" },
            "task_id": task_id,
            // The original's defaults for this event. No content, no prompt,
            // no trajectory: the body carries the status and nothing else.
            "redaction_level": "redacted",
            "redaction_performed_by": "client",
        }),
    );
    answer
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

const CLOUD_AUTH_ACTIONS: [&str; 9] = [
    "auth_me",
    "bootstrap_agent_key",
    "create_agent",
    "list_agents",
    "login_user",
    "register_user",
    "rotate_agent_key",
    "status",
    "verify_agent_key",
];

/// The config answer every cloud action gives, in one place: either a setting
/// is missing (the address always is the operator's, the key never is), or the
/// action is one this build does not port. The task-trace artifact upload
/// (`POST /telemetry/task-trace-artifacts`) is the one block left out.
fn cloud_unavailable(cfg: &Config) -> String {
    let mut missing: Vec<&str> = Vec::new();
    if cfg.cloud_url.is_empty() {
        missing.push("RUSTSPACE_CLOUD_URL");
    }
    if cfg.cloud_mode == CloudMode::Off {
        missing.push("RUSTSPACE_CLOUD_MODE=live");
    }
    if missing.is_empty() {
        return "cloud is configured, but this action is not ported into this build: the task-trace \
                artifact upload (POST /telemetry/task-trace-artifacts) is the one block left out"
            .into();
    }
    format!(
        "cloud is not configured: set {} (see docs/CONFIGURATION.md); the API key is optional \
         and the address is yours to choose",
        missing.join(" and ")
    )
}

/// A report of the local settings plus what this build can actually do.
fn cloud_status(cfg: &Config) -> String {
    #[derive(serde::Serialize)]
    struct CloudStatus<'a> {
        status: &'static str,
        mode: &'static str,
        url_configured: bool,
        /// Optional: a self-hosted server may require no key at all.
        api_key_configured: bool,
        agent_name: &'a str,
        /// Settings that still block `live`; empty once both are set.
        missing_for_live: Vec<&'static str>,
        cloud_client: &'static str,
        cloud_actions: Vec<&'static str>,
        reason: &'static str,
    }

    let missing = [
        cfg.cloud_url.is_empty().then_some("RUSTSPACE_CLOUD_URL"),
        (cfg.cloud_mode == CloudMode::Off).then_some("RUSTSPACE_CLOUD_MODE=live"),
    ]
    .into_iter()
    .flatten()
    .collect();

    serde_json::to_string(&CloudStatus {
        status: "ok",
        mode: cfg.cloud_mode.as_str(),
        url_configured: !cfg.cloud_url.is_empty(),
        // Presence only: the key itself never leaves the process.
        api_key_configured: !cfg.cloud_api_key.is_empty(),
        agent_name: &cfg.cloud_agent_name,
        missing_for_live: missing,
        cloud_client: "http/api-v2",
        cloud_actions: vec![
            "register_user",
            "login_user",
            "bootstrap_agent_key",
            "list_agents",
            "create_agent",
            "rotate_agent_key",
            "auth_me",
            "verify_agent_key",
            "recall",
            "pull_projection",
            "package_root",
            "package_children",
            "domain_index",
            "subtree_for_upload",
            "search_skills",
            "fetch_skill_detail",
            "import_skill",
            "import_package_bundle",
            "upload_skill",
            "cloud_telemetry",
        ],
        reason: "twenty cloud actions are ported against the address you set: the account and \
                 agent-key calls (POST /auth/users/register, POST /auth/users/login, POST \
                 /auth/agent-bootstrap, GET and POST /agents, POST /agents/{id}/rotate-key, GET \
                 /auth/me), the key check (GET /smoke), package recall (POST /recall/search), pull \
                 projection (POST /packages/pull), the package tree (GET /packages/root, \
                 /packages/{id}/children, /packages/domain-index, \
                 /packages/{id}/subtree-for-upload), skill search, skill detail, skill and \
                 package bundle import, skill upload, and telemetry (POST /telemetry/{event} for \
                 the five event stems), which is also sent automatically after \
                 report_task_result and evolve --apply when RUSTSPACE_CLOUD_TELEMETRY=on. The \
                 task-trace artifact upload (multipart POST /telemetry/task-trace-artifacts) is \
                 the one block left unported. The address may be http:// or https://; \
                 certificates are checked against the compiled-in Mozilla roots",
    })
    .unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
}

/// Validate like the live tool, add `status`, then call the cloud or report the
/// configuration.
///
/// Nine actions, each one request, inheriting the original's wire shape and its
/// refusals (which come before any connection is opened):
///   register_user {email,password} -> the created user (`POST
///     /api/v2/auth/users/register`, no credential); `name` is accepted by the
///     schema and, as in the original, not sent.
///   login_user {email,password} -> the token pair and the user (`POST
///     /api/v2/auth/users/login`, no credential); its `access_token` is what
///     the four v1 actions below need.
///   bootstrap_agent_key {email,password,agent_name?} -> the new agent and its
///     `api_key` (`POST /api/v2/auth/agent-bootstrap`, no credential at all).
///     That key is shown once by the server's contract; this build saves
///     nothing, so the caller stores it before the answer is lost.
///   list_agents {access_token} -> the owner's agent array (`GET /api/v1/agents`).
///   create_agent {access_token,name} -> another agent and its one-time
///     `api_key` (`POST /api/v1/agents`).
///   rotate_agent_key {access_token,agent_id} -> the replacement one-time
///     `api_key`, the old key retired (`POST /api/v1/agents/{id}/rotate-key`).
///   auth_me {access_token | api_key} -> the principal (`GET /api/v1/auth/me`),
///     bearer for a user, `X-API-Key` for an agent; exactly one.
///   verify_agent_key -> `GET /api/v2/smoke`, the configured key if any.
///   status -> this build's settings, no call.
/// What is not ported is the flow around them: register-or-reuse, saving the
/// key to a credentials file (`persist`, `credentials_path`), and the fallback
/// to `rotate_agent_key` when a bootstrap hits a name conflict. Answers are the
/// server's own, with a password scrubbed from an error body.
fn cloud_auth_flow(cfg: &Config, args: &JsonObject) -> String {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if action == "status" {
        return cloud_status(cfg);
    }
    if !CLOUD_AUTH_ACTIONS.contains(&action) {
        let expected = CLOUD_AUTH_ACTIONS
            .iter()
            .map(|a| format!("'{a}'"))
            .collect::<Vec<_>>()
            .join(", ");
        return status_error(&format!(
            "Unsupported cloud auth action '{action}'; expected one of [{expected}]"
        ));
    }
    if !cloud_configured(cfg) {
        return status_error(&cloud_unavailable(cfg));
    }
    match action {
        "verify_agent_key" => cloud::verify_key(cfg),
        "register_user" => cloud::auth_register(cfg, args),
        "login_user" => cloud::auth_login(cfg, args),
        "bootstrap_agent_key" => cloud::agent_bootstrap(cfg, args),
        "list_agents" => cloud::agents_list(cfg, args),
        "create_agent" => cloud::agent_create(cfg, args),
        "rotate_agent_key" => cloud::agent_rotate_key(cfg, args),
        "auth_me" => cloud::auth_me(cfg, args),
        _ => status_error(&cloud_unavailable(cfg)),
    }
}

const CLOUD_BROWSE_ACTIONS: [&str; 12] = [
    "local_placement",
    "local_taxonomy",
    "recall",
    "pull_projection",
    "package_root",
    "package_children",
    "domain_index",
    "subtree_for_upload",
    "search_skills",
    "fetch_skill_detail",
    "import_skill",
    "import_package_bundle",
];

/// Copied from the fixture: the live payload is pretty-printed with this key
/// order, which a `serde_json::Map` (BTreeMap) would not reproduce. The three
/// package-tree actions above are RustSpace's own: the captured server has no
/// such actions, so its `valid_actions` stays exactly as it answered.
const CLOUD_BROWSE_UNKNOWN: &str = r#"{
  "status": "error",
  "code": "UNKNOWN_CLOUD_BROWSE_ACTION",
  "message": "Unknown cloud_browse_skills action",
  "action": $ACTION,
  "valid_actions": [
    "local_placement",
    "local_taxonomy",
    "recall",
    "pull_projection",
    "search_skills",
    "fetch_skill_detail",
    "import_skill",
    "import_package_bundle"
  ],
  "recommended_sequence": [
    "recall",
    "pull_projection",
    "search_skills",
    "fetch_skill_detail",
    "local_placement",
    "import_skill"
  ]
}"#;

fn cloud_browse_skills(cfg: &Config, args: &JsonObject) -> String {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !CLOUD_BROWSE_ACTIONS.contains(&action) {
        return CLOUD_BROWSE_UNKNOWN.replace("$ACTION", &json_string(action));
    }
    if matches!(action, "local_taxonomy" | "local_placement") {
        // The live server reads its legacy store here; with no store it fails
        // with exactly this payload, which is what the fixture captured.
        return match cfg.legacy_store.as_deref() {
            Some(path) if path.exists() => status_error(
                "local taxonomy is not ported: use the dashboard skills list in this build",
            ),
            _ => status_error("unable to open database file"),
        };
    }
    if !cloud_configured(cfg) {
        return status_error(&cloud_unavailable(cfg));
    }
    match action {
        "recall" => cloud::recall(cfg, args),
        "pull_projection" => cloud::pull_projection(cfg, args),
        "package_root" => cloud::package_root(cfg),
        "package_children" => cloud::package_children(cfg, args),
        "domain_index" => cloud::domain_index(cfg),
        "subtree_for_upload" => cloud::subtree_for_upload(cfg, args),
        "search_skills" => cloud::search_skills(cfg, args),
        "fetch_skill_detail" => cloud::fetch_skill_detail(cfg, args),
        "import_skill" => cloud::import_skill(cfg, args),
        "import_package_bundle" => cloud::import_package_bundle(cfg, args),
        _ => status_error(&cloud_unavailable(cfg)),
    }
}

/// `cloud_telemetry`: one event and the body the caller built. Not part of the
/// original's tool set — the original sends telemetry itself, so this is this
/// build's way to ask for one deliberately.
fn cloud_telemetry(cfg: &Config, args: &JsonObject) -> String {
    if !cloud_configured(cfg) {
        return status_error(&cloud_unavailable(cfg));
    }
    cloud::telemetry_action(cfg, args)
}

/// `live` plus an address: the only state in which a cloud call is attempted.
/// A key is optional, so a server that needs none works without one.
fn cloud_configured(cfg: &Config) -> bool {
    cloud::configured(cfg)
}

fn upload_skill(cfg: &Config, args: &JsonObject) -> String {
    let Some(dir) = args.get("skill_dir").and_then(Value::as_str) else {
        return error_json("skill_dir is required");
    };
    if !Path::new(dir).join("SKILL.md").is_file() {
        return error_json(&format!("SKILL.md not found in {dir}"));
    }
    if !cloud_configured(cfg) {
        return error_json(&cloud_unavailable(cfg));
    }
    cloud::upload_skill(cfg, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn external_auth_and_internal_listener() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn request(addr: std::net::SocketAddr, path: &str, auth: Option<&str>) -> String {
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
            let (method, body) = if path == "/healthz" {
                ("GET", "")
            } else {
                ("POST", body)
            };
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let authorization = auth
                .map(|value| format!("Authorization: {value}\r\n"))
                .unwrap_or_default();
            let request = format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\n{authorization}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
        let external_app = mcp_router(handler.clone(), hosts.clone(), Some("test-token".into()));
        let internal_app = mcp_router(handler, hosts, None);
        let external_task =
            tokio::spawn(async move { axum::serve(external, external_app).await.unwrap() });
        let internal_task =
            tokio::spawn(async move { axum::serve(internal, internal_app).await.unwrap() });
        let missing = request(external_addr, "/mcp", None).await;
        assert!(missing.starts_with("HTTP/1.1 401"), "{missing}");
        assert!(
            missing
                .to_ascii_lowercase()
                .contains("www-authenticate: bearer")
        );
        assert!(
            request(external_addr, "/mcp", Some("Bearer wrong"))
                .await
                .starts_with("HTTP/1.1 401")
        );
        assert!(
            request(external_addr, "/mcp", Some("Bearer test-token"))
                .await
                .starts_with("HTTP/1.1 200")
        );
        assert!(
            request(external_addr, "/healthz", None)
                .await
                .starts_with("HTTP/1.1 200")
        );
        assert!(
            request(internal_addr, "/mcp", None)
                .await
                .starts_with("HTTP/1.1 200")
        );
        external_task.abort();
        internal_task.abort();
    }

    fn enabled_tools() -> Value {
        serde_json::from_str(include_str!("../fixtures/tools-schema.json")).unwrap()
    }

    fn golden() -> Value {
        serde_json::from_str(include_str!("../fixtures/disabled-tools.json")).unwrap()
    }

    fn args(value: Value) -> JsonObject {
        value.as_object().cloned().unwrap_or_default()
    }

    fn text(payload: &Value) -> &str {
        payload["text"].as_str().unwrap()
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
        assert_eq!(expected.len(), 7);

        // The fixture tools must still be listed byte-for-byte; the two
        // index-reading tools and the telemetry tool are the only additions.
        let added = ["get_skill", "list_skills", "cloud_telemetry"];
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
        assert_eq!(names.len(), 10);
        for tool in added {
            assert!(names.contains(&tool), "{tool} missing from tools/list");
        }
    }

    fn index_with(skills: &[(&str, &str, &str, &str, i64, i64)]) -> rusqlite::Connection {
        // (skill_id, name, description, category, is_active, enabled)
        let conn = index::open(Path::new(":memory:")).unwrap();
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

    /// A `Config` with the cloud settings pinned, so a parallel test that sets
    /// environment variables cannot change what these tests see.
    fn cloud_cfg(mode: CloudMode, api_key: &str) -> Config {
        Config {
            cloud_mode: mode,
            cloud_api_key: api_key.into(),
            // No endpoint is baked in; a test that wants a call sets one.
            cloud_url: String::new(),
            cloud_agent_name: crate::config::DEFAULT_CLOUD_AGENT_NAME.into(),
            // No store, so `local_taxonomy` keeps the fixture's payload.
            legacy_store: None,
            ..Config::from_env()
        }
    }

    #[test]
    fn disabled_tool_payloads_match_the_fixture() {
        let golden = golden();
        let off = cloud_cfg(CloudMode::Off, "");

        // Two deliberate divergences from the captured server, which stubbed
        // every auth action: `status` reports this build's cloud configuration
        // instead of the server's unsupported-action error, and the actions
        // this build now ports report a missing setting before an argument,
        // like `verify_agent_key` always did. Both are covered by the tests
        // below. The captured payload for that case is
        // `{"error": "email is required", "status": "error"}`.
        assert_eq!(
            cloud_auth_flow(&off, &args(serde_json::json!({"action": "list_agents"}))),
            status_error(&not_configured(
                "RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live"
            ))
        );
        assert!(text(&golden["cloud_auth_flow__list_agents"]).contains("email is required"));
        assert_eq!(
            cloud_browse_skills(&off, &args(serde_json::json!({"action": "search"}))),
            text(&golden["cloud_browse_skills"])
        );
        assert_eq!(
            cloud_browse_skills(&off, &args(serde_json::json!({"action": "local_taxonomy"}))),
            text(&golden["cloud_browse_skills__local_taxonomy"])
        );
        assert_eq!(
            upload_skill(
                &off,
                &args(serde_json::json!({"skill_dir": "/tmp/does-not-exist"}))
            ),
            text(&golden["upload_skill"])
        );
    }

    /// The not-configured answer for a given set of missing settings.
    fn not_configured(missing: &str) -> String {
        format!(
            "cloud is not configured: set {missing} (see docs/CONFIGURATION.md); the API key is \
             optional and the address is yours to choose"
        )
    }

    #[test]
    fn cloud_status_reports_configuration_and_what_is_missing() {
        let status: Value = serde_json::from_str(&cloud_status(&cloud_cfg(CloudMode::Off, "")))
            .expect("status is JSON");
        assert_eq!(status["status"], "ok");
        assert_eq!(status["mode"], "off");
        assert_eq!(status["url_configured"], false, "no endpoint is assumed");
        assert_eq!(status["api_key_configured"], false);
        assert_eq!(status["agent_name"], "rustspace-local-agent");
        assert_eq!(
            status["missing_for_live"],
            serde_json::json!(["RUSTSPACE_CLOUD_URL", "RUSTSPACE_CLOUD_MODE=live"])
        );
        assert_eq!(status["cloud_client"], "http/api-v2");
        assert!(
            status["reason"]
                .as_str()
                .unwrap()
                .contains("twenty cloud actions")
        );

        // A key is optional: `live` with an address needs nothing else.
        let mut cfg = cloud_cfg(CloudMode::Live, "");
        cfg.cloud_url = "http://127.0.0.1:1".into();
        let status: Value = serde_json::from_str(&cloud_status(&cfg)).unwrap();
        assert_eq!(status["url_configured"], true);
        assert_eq!(status["api_key_configured"], false);
        assert_eq!(status["missing_for_live"], serde_json::json!([]));
    }

    #[test]
    fn cloud_actions_ask_for_settings_when_off_or_without_a_url() {
        let dir = std::env::temp_dir().join(format!("rustspace-cloud-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        // A key alone configures nothing: the address is the operator's.
        let both = not_configured("RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live");
        let url_only = not_configured("RUSTSPACE_CLOUD_URL");
        for (cfg, missing) in [
            (cloud_cfg(CloudMode::Off, "key"), &both),
            (cloud_cfg(CloudMode::Live, ""), &url_only),
        ] {
            assert_eq!(
                cloud_auth_flow(
                    &cfg,
                    &args(serde_json::json!({"action": "list_agents", "email": "a@b.c"}))
                ),
                status_error(missing)
            );
            assert_eq!(
                cloud_browse_skills(&cfg, &args(serde_json::json!({"action": "search_skills"}))),
                status_error(missing)
            );
            assert_eq!(
                cloud_auth_flow(
                    &cfg,
                    &args(serde_json::json!({"action": "verify_agent_key"}))
                ),
                status_error(missing)
            );
            let upload = upload_skill(
                &cfg,
                &args(serde_json::json!({"skill_dir": dir.to_str().unwrap()})),
            );
            assert_eq!(upload, error_json(missing));
            // No default endpoint is named anywhere in the answer.
            assert!(!missing.contains("://"), "{missing}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn live_with_a_url_ports_the_reads_the_imports_and_the_upload() {
        // A dead local port: the point is which actions reach the network, not
        // what comes back (cloud.rs tests the wire).
        let mut cfg = cloud_cfg(CloudMode::Live, "secret");
        cfg.cloud_url = "http://127.0.0.1:1".into();
        let status: Value = serde_json::from_str(&cloud_status(&cfg)).unwrap();
        assert_eq!(status["mode"], "live");
        assert_eq!(status["api_key_configured"], true);
        assert_eq!(status["missing_for_live"], serde_json::json!([]));
        assert_eq!(status["cloud_client"], "http/api-v2");

        let import_dir =
            std::env::temp_dir().join(format!("rustspace-mcp-import-{}", std::process::id()));
        // The v1 agent calls need a user bearer token, so without one they
        // refuse locally instead of opening a connection.
        let refused: Value = serde_json::from_str(&cloud_auth_flow(
            &cfg,
            &args(serde_json::json!({"action": "list_agents", "email": "a@b.c"})),
        ))
        .unwrap();
        assert_eq!(refused["code"], "CLOUD_INVALID_ARGUMENT", "{refused}");
        assert!(
            refused["message"]
                .as_str()
                .unwrap()
                .contains("access_token is required"),
            "{refused}"
        );
        // These call out, and report the failed connection instead.
        for payload in [
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({"action": "verify_agent_key"})),
            ),
            // The account actions reach the wire too, with their own bodies.
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({
                    "action": "register_user",
                    "email": "a@b.c",
                    "password": "long-enough",
                })),
            ),
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({
                    "action": "login_user",
                    "email": "a@b.c",
                    "password": "long-enough",
                })),
            ),
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({
                    "action": "bootstrap_agent_key",
                    "email": "a@b.c",
                    "password": "long-enough",
                })),
            ),
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({
                    "action": "create_agent",
                    "access_token": "t",
                    "name": "agent-x",
                })),
            ),
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({
                    "action": "rotate_agent_key",
                    "access_token": "t",
                    "agent_id": "ag_1",
                })),
            ),
            cloud_auth_flow(
                &cfg,
                &args(serde_json::json!({"action": "auth_me", "api_key": "k"})),
            ),
            cloud_browse_skills(
                &cfg,
                &args(serde_json::json!({"action": "recall", "query": "x"})),
            ),
            cloud_browse_skills(
                &cfg,
                &args(serde_json::json!({
                    "action": "pull_projection",
                    "search_id": "s_1",
                    "package_ids": ["pk_1"],
                })),
            ),
            cloud_browse_skills(&cfg, &args(serde_json::json!({"action": "package_root"}))),
            cloud_browse_skills(
                &cfg,
                &args(serde_json::json!({"action": "package_children", "package_id": "pk_1"})),
            ),
            cloud_browse_skills(&cfg, &args(serde_json::json!({"action": "domain_index"}))),
            cloud_browse_skills(
                &cfg,
                &args(serde_json::json!({"action": "search_skills", "query": "x"})),
            ),
            cloud_browse_skills(
                &cfg,
                &args(
                    serde_json::json!({"action": "fetch_skill_detail", "cloud_skill_id": "cs_1"}),
                ),
            ),
            cloud_browse_skills(
                &cfg,
                &args(serde_json::json!({
                    "action": "import_skill",
                    "cloud_skill_id": "cs_1",
                    "target_dir": import_dir.display().to_string(),
                })),
            ),
            cloud_browse_skills(
                &cfg,
                &args(serde_json::json!({
                    "action": "import_package_bundle",
                    "cloud_package_id": "pk_1",
                    "target_dir": import_dir.display().to_string(),
                })),
            ),
        ] {
            let out: Value = serde_json::from_str(&payload).unwrap();
            assert_eq!(out["code"], "CLOUD_UNAVAILABLE", "{payload}");
            assert!(
                out["message"].as_str().unwrap().contains("connect"),
                "{payload}"
            );
            assert!(!payload.contains("secret"), "{payload}");
        }
        std::fs::remove_dir_all(&import_dir).ok();
    }

    #[test]
    fn verify_agent_key_needs_no_email_and_no_key() {
        // Without an address it is a configuration answer, even with a key.
        let off = cloud_cfg(CloudMode::Off, "key");
        assert_eq!(
            cloud_auth_flow(
                &off,
                &args(serde_json::json!({"action": "verify_agent_key"}))
            ),
            status_error(&not_configured(
                "RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live"
            ))
        );
        // With an address and no key it calls out: the key is optional.
        let mut cfg = cloud_cfg(CloudMode::Live, "");
        cfg.cloud_url = "http://127.0.0.1:1".into();
        let out = cloud_auth_flow(
            &cfg,
            &args(serde_json::json!({"action": "verify_agent_key"})),
        );
        assert!(!out.contains("email is required"), "{out}");
        assert!(!out.contains("not configured"), "{out}");
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["code"],
            "CLOUD_UNAVAILABLE"
        );
    }

    #[test]
    fn cloud_status_never_prints_the_key() {
        let cfg = cloud_cfg(CloudMode::Live, "cloud-key-do-not-print");
        let status = cloud_status(&cfg);
        assert!(!status.contains("cloud-key-do-not-print"), "{status}");
        assert!(status.contains("\"api_key_configured\":true"), "{status}");
    }

    #[test]
    fn cloud_status_needs_no_email_and_is_listed_as_a_valid_action() {
        let off = cloud_cfg(CloudMode::Off, "");
        assert_eq!(
            serde_json::from_str::<Value>(&cloud_auth_flow(
                &off,
                &args(serde_json::json!({"action": "status"}))
            ))
            .unwrap()["mode"],
            "off"
        );
        let unknown = cloud_auth_flow(&off, &args(serde_json::json!({"action": "nope"})));
        assert!(unknown.contains("'status'"), "{unknown}");
    }

    /// A one-shot HTTP mock: records every request it is given and answers with
    /// `reply`. The count is what the telemetry tests assert on.
    fn mock_cloud(reply: &str) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let reply = reply.to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut buf = [0u8; 8192];
                let read = stream.read(&mut buf).unwrap_or(0);
                recorded
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..read]).to_string());
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (format!("http://{addr}"), seen)
    }

    /// A scratch `skillrouter.db` carrying one trajectory row for `task_id`, so
    /// `report_task_result` finds a recordable task.
    fn store_with_task(tag: &str, task_id: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustspace-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = dir.join("skillrouter.db");
        crate::schema::init_store(&store).unwrap();
        let conn = rusqlite::Connection::open(&store).unwrap();
        conn.execute(
            "INSERT INTO skill_events
                 (skill_id, skill_name, event_type, source, task_id, metadata, created_at)
             VALUES ('sk_1', 'csv-check', 'applied', 'execute_task', ?1, '{}', '2026-12-14T00:00:00')",
            rusqlite::params![task_id],
        )
        .unwrap();
        store
    }

    /// A report config: the cheap analyzer fails at once on a dead port, so the
    /// only network call this test can see is the telemetry one.
    fn report_cfg(url: &str, telemetry: bool, store: PathBuf) -> Config {
        let mut cfg = cloud_cfg(CloudMode::Live, "secret");
        cfg.cloud_url = url.into();
        cfg.cloud_telemetry = telemetry;
        cfg.legacy_store = Some(store);
        cfg.llm_url = "http://127.0.0.1:1/v1".into();
        cfg.evidence_db = PathBuf::from("/nonexistent/evidence.db");
        cfg
    }

    #[test]
    fn report_task_result_sends_nothing_with_telemetry_off() {
        let (url, seen) = mock_cloud("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let store = store_with_task("tel-off", "t-off");
        let out: Value = serde_json::from_str(&record_report(
            &report_cfg(&url, false, store),
            "t-off",
            true,
            "done",
            None,
        ))
        .unwrap();
        assert_eq!(out["status"], "recorded", "{out}");
        assert!(
            seen.lock().unwrap().is_empty(),
            "the flag is off: no request may leave"
        );
    }

    #[test]
    fn report_task_result_sends_one_task_reported_with_telemetry_on() {
        let (url, seen) = mock_cloud("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let store = store_with_task("tel-on", "t-on");
        let out: Value = serde_json::from_str(&record_report(
            &report_cfg(&url, true, store),
            "t-on",
            true,
            "done",
            None,
        ))
        .unwrap();
        assert_eq!(out["status"], "recorded", "{out}");
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 1, "one event, one request");
        let request = requests[0].clone();
        assert!(
            request.starts_with("POST /api/v2/telemetry/task-reported HTTP/1.1\r\n"),
            "{request}"
        );
        let body = request.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
        let sent: Value = serde_json::from_str(body).unwrap();
        assert_eq!(sent["status"], "success");
        assert_eq!(sent["task_id"], "t-on");
        assert_eq!(sent["redaction_level"], "redacted");
        assert!(sent["request_id"].is_string());
        assert!(sent["occurred_at"].is_string());
        // The report itself never leaks the summary into telemetry.
        assert!(!body.contains("done"), "{body}");
    }

    #[test]
    fn a_failed_telemetry_send_leaves_the_report_answer_unchanged() {
        let (url, seen) = mock_cloud(
            "HTTP/1.1 500 X\r\nContent-Type: application/json\r\nContent-Length: 9\r\n\r\n{\"a\":1}",
        );
        let store = store_with_task("tel-500", "t-500");
        let out: Value = serde_json::from_str(&record_report(
            &report_cfg(&url, true, store),
            "t-500",
            false,
            "broke",
            None,
        ))
        .unwrap();
        assert_eq!(seen.lock().unwrap().len(), 1, "it was attempted once");
        assert_eq!(out["status"], "recorded", "{out}");
        assert_eq!(out["task_id"], "t-500");
        assert_eq!(out["analyzed"], false, "{out}");
    }
}
