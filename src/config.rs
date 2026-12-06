//! Configuration from environment with local defaults.

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    /// Skill directories scanned for `SKILL.md`.
    pub skill_dirs: Vec<PathBuf>,
    /// Index database. Deliberately separate from OpenSpace's own
    /// `skillrouter.db`: two writers on one SQLite file is a locking bug.
    pub index_db: PathBuf,
    /// Embedding endpoint (F2LLM, OpenAI-compatible).
    pub embed_url: String,
    pub embed_model: String,
    pub embed_key: String,
    /// MCP listener.
    pub mcp_addr: String,
    /// Dashboard listener.
    pub dashboard_addr: String,
    /// Built React dashboard (`dist`), served as static files.
    pub dashboard_dist: Option<PathBuf>,
    /// Old OpenSpace store, read-only: flags, counters, categories.
    pub legacy_store: Option<PathBuf>,
    /// Evolution diff store (`evidence.db`); same path rule the dashboard uses.
    pub evidence_db: PathBuf,
    /// Root that holds `staging/` and the evolution artifacts.
    pub evolution_root: PathBuf,
    /// OpenAI-compatible chat endpoint for `fix_skill` and the evolution
    /// authoring path. Local the gateway by default.
    pub llm_url: String,
    pub llm_model: String,
    /// Bearer for the chat endpoint from `SKILLROUTER_LLM_KEY`.
    pub llm_key: String,
}

fn env_path(name: &str) -> Option<PathBuf> {
    non_empty(name).map(PathBuf::from)
}

/// A set, non-blank variable. Never logged: callers only store the value.
fn non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> Self {
        let skill_dirs = std::env::var("SKILLROUTER_DIRS")
            .ok()
            .map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                [".agents/skills", ".claude/skills", ".local/optional-skills"]
                    .iter()
                    .map(|suffix| PathBuf::from(&home).join(suffix))
                    .collect()
            });

        let data_home = std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                PathBuf::from(home).join(".local/share")
            });

        let legacy_store = Some(
            env_path("SKILLROUTER_LEGACY_STORE")
                .unwrap_or_else(|| data_home.join("skillrouter/skillrouter.db")),
        );
        // `evidence.db` sits beside `skillrouter.db` unless overridden, the same
        // rule the dashboard has used since the Python engine ran.
        let evidence_db = env_path("SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH")
            .or_else(|| {
                legacy_store
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(|dir| dir.join("evidence.db"))
            })
            .unwrap_or_else(|| data_home.join("skillrouter/evidence.db"));
        let evolution_root = env_path("SKILLROUTER_EVOLUTION_STORAGE_ROOT")
            .map(|root| root.join(".openspace/evolution"))
            .or_else(|| {
                legacy_store
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(|dir| dir.join("evolution"))
            })
            .unwrap_or_else(|| data_home.join("skillrouter/evolution"));

        Self {
            skill_dirs,
            index_db: env_path("SKILLROUTER_DB")
                .unwrap_or_else(|| data_home.join("skillrouter/index.db")),
            embed_url: std::env::var("EMBEDDING_BASE_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:PORT/v1".into())
                .trim_end_matches('/')
                .to_string(),
            embed_model: std::env::var("EMBEDDING_MODEL")
                .unwrap_or_else(|_| "embedding-model".into()),
            embed_key: std::env::var("EMBEDDING_API_KEY").unwrap_or_default(),
            mcp_addr: std::env::var("SKILLROUTER_MCP_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:8081".into()),
            dashboard_addr: std::env::var("SKILLROUTER_DASHBOARD_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:7788".into()),
            dashboard_dist: env_path("SKILLROUTER_DASHBOARD_DIST"),
            legacy_store,
            evidence_db,
            evolution_root,
            llm_url: std::env::var("SKILLROUTER_LLM_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:PORT/v1".into())
                .trim_end_matches('/')
                .to_string(),
            llm_model: std::env::var("SKILLROUTER_LLM_MODEL")
                .unwrap_or_else(|_| "OpenSpace".into()),
            llm_key: non_empty("SKILLROUTER_LLM_KEY").unwrap_or_default(),
        }
    }
}
