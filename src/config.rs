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
    /// Chat endpoint for `fix_skill` and the evolution authoring path. Empty
    /// when not configured. `llm_protocol` says how it is spoken to.
    pub llm_url: String,
    pub llm_model: String,
    /// Wire format of `llm_url`: OpenAI-compatible `/chat/completions` or
    /// Anthropic `/messages`. Anthropic has no OpenAI-compatible route.
    pub llm_protocol: LlmProtocol,
    /// Bearer for the chat endpoint from `RUSTSPACE_LLM_KEY` (legacy
    /// `SKILLROUTER_LLM_KEY` still reads).
    pub llm_key: String,
    /// Cloud API base URL, set by the operator. Empty means "not configured":
    /// nothing is assumed, no service is baked in. Not a secret.
    pub cloud_url: String,
    /// Optional credential for that API. Never logged: the tools report only
    /// whether it is set, and a request carries no auth header without it.
    pub cloud_api_key: String,
    /// Agent name the cloud tools report; same default as the fixture schema.
    pub cloud_agent_name: String,
    /// `off` leaves every cloud call at a configuration answer. `live` needs
    /// `cloud_url`; the key stays optional.
    pub cloud_mode: CloudMode,
    /// `RUSTSPACE_CLOUD_TELEMETRY`: when set to `on`, `report_task_result` and
    /// `evolve --apply` send their own `task-reported` / `evolve-reported`
    /// event. Off by default, so nothing leaves the process unasked.
    pub cloud_telemetry: bool,
}

/// Agent name used when `RUSTSPACE_CLOUD_AGENT_NAME` is unset.
pub const DEFAULT_CLOUD_AGENT_NAME: &str = "rustspace-local-agent";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloudMode {
    #[default]
    Off,
    Live,
}

impl CloudMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Live => "live",
        }
    }

    /// `RUSTSPACE_CLOUD_MODE`: `off` unless it is exactly `live`. A typo warns
    /// once and stays `off`, so a misspelt value never opens a network path.
    fn from_env() -> Self {
        let raw = env_var("CLOUD_MODE")
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty());
        match raw.as_deref() {
            Some("live") => Self::Live,
            None | Some("off") => Self::Off,
            Some(other) => {
                let mut warned = WARNED_LEGACY
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !warned.contains(&"CLOUD_MODE_VALUE") {
                    warned.push("CLOUD_MODE_VALUE");
                    tracing::warn!(
                        value = other,
                        "RUSTSPACE_CLOUD_MODE must be `off` or `live`; using `off`"
                    );
                }
                Self::Off
            }
        }
    }
}

/// How the chat endpoint is spoken to. Anthropic has no OpenAI-compatible
/// `/chat/completions`, so a `RUSTSPACE_LLM_URL` under `api.anthropic.com`
/// needs the `messages` protocol instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LlmProtocol {
    /// `POST {url}/chat/completions`, bearer auth. The default, and the only
    /// one a local or gateway endpoint needs.
    #[default]
    Openai,
    /// `POST {url}/messages`, `x-api-key` + `anthropic-version`.
    Anthropic,
}

impl LlmProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    /// `RUSTSPACE_LLM_PROTOCOL`: `openai` unless it is exactly `anthropic`. An
    /// empty value and an unknown one both stay `openai`; only the unknown one
    /// warns, once, because the installer never writes a value it does not
    /// understand.
    fn from_env() -> Self {
        let raw = env_var("LLM_PROTOCOL")
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty());
        match raw.as_deref() {
            Some("anthropic") => Self::Anthropic,
            None | Some("openai") => Self::Openai,
            Some(other) => {
                let mut warned = WARNED_LEGACY
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !warned.contains(&"LLM_PROTOCOL_VALUE") {
                    warned.push("LLM_PROTOCOL_VALUE");
                    tracing::warn!(
                        value = other,
                        "RUSTSPACE_LLM_PROTOCOL must be `openai` or `anthropic`; using `openai`"
                    );
                }
                Self::Openai
            }
        }
    }
}

/// Names already reported as retired, so the warning is one per name no matter
/// how often the variable is read.
static WARNED_LEGACY: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

/// `RUSTSPACE_CLOUD_TELEMETRY`: `on` only when it says exactly that. A typo
/// warns once and stays off, so a misspelt value never starts sending.
fn telemetry_from_env() -> bool {
    let raw = env_var("CLOUD_TELEMETRY")
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    match raw.as_deref() {
        Some("on") => true,
        None | Some("off") => false,
        Some(other) => {
            let mut warned = WARNED_LEGACY
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !warned.contains(&"CLOUD_TELEMETRY_VALUE") {
                warned.push("CLOUD_TELEMETRY_VALUE");
                tracing::warn!(
                    value = other,
                    "RUSTSPACE_CLOUD_TELEMETRY must be `off` or `on`; using `off`"
                );
            }
            false
        }
    }
}

/// `RUSTSPACE_<name>`, else the pre-rename `SKILLROUTER_<name>`, else `None`.
/// The old name warns once and never wins over the new one.
pub fn env_var(name: &'static str) -> Option<String> {
    // `var_os`: a value that is not valid UTF-8 still counts as set, so auth
    // and paths fail closed instead of silently falling back to a default.
    if let Some(value) = std::env::var_os(format!("RUSTSPACE_{name}")) {
        return Some(value.to_string_lossy().into_owned());
    }
    let legacy = format!("SKILLROUTER_{name}");
    let value = std::env::var_os(&legacy)?.to_string_lossy().into_owned();
    let mut warned = WARNED_LEGACY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !warned.contains(&name) {
        warned.push(name);
        tracing::warn!("{legacy} is deprecated; use RUSTSPACE_{name}");
    }
    Some(value)
}

fn env_path(name: &'static str) -> Option<PathBuf> {
    non_empty(name).map(PathBuf::from)
}

/// A set, non-blank variable. Never logged: callers only store the value.
fn non_empty(name: &'static str) -> Option<String> {
    env_var(name)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// `$XDG_DATA_HOME/rustspace`, unless only the pre-rename `skillrouter`
/// directory exists: an install that never set a path keeps reading its old
/// store instead of starting empty after the upgrade.
fn data_dir(data_home: PathBuf) -> PathBuf {
    let current = data_home.join("rustspace");
    let previous = data_home.join("skillrouter");
    if current.exists() || !previous.exists() {
        return current;
    }
    let mut warned = WARNED_LEGACY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !warned.contains(&"DATA_DIR") {
        warned.push("DATA_DIR");
        tracing::warn!(
            path = %previous.display(),
            "using the pre-rename data directory; set the RUSTSPACE_* paths to move to rustspace/"
        );
    }
    previous
}

impl Config {
    pub fn from_env() -> Self {
        let skill_dirs = env_var("DIRS")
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

        let data_home = data_dir(
            std::env::var("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| {
                    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                    PathBuf::from(home).join(".local/share")
                }),
        );

        let legacy_store =
            Some(env_path("LEGACY_STORE").unwrap_or_else(|| data_home.join("skillrouter.db")));
        // `evidence.db` sits beside `skillrouter.db` unless overridden, the same
        // rule the dashboard has used since the Python engine ran.
        let evidence_db = env_path("EVOLUTION_EVIDENCE_DB_PATH")
            .or_else(|| {
                legacy_store
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(|dir| dir.join("evidence.db"))
            })
            .unwrap_or_else(|| data_home.join("evidence.db"));
        let evolution_root = env_path("EVOLUTION_STORAGE_ROOT")
            .map(|root| root.join(".openspace/evolution"))
            .or_else(|| {
                legacy_store
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .map(|dir| dir.join("evolution"))
            })
            .unwrap_or_else(|| data_home.join("evolution"));

        Self {
            skill_dirs,
            index_db: env_path("DB").unwrap_or_else(|| data_home.join("index.db")),
            embed_url: std::env::var("EMBEDDING_BASE_URL")
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_string(),
            embed_model: std::env::var("EMBEDDING_MODEL").unwrap_or_default(),
            embed_key: std::env::var("EMBEDDING_API_KEY").unwrap_or_default(),
            mcp_addr: env_var("MCP_ADDR").unwrap_or_else(|| "127.0.0.1:8081".into()),
            dashboard_addr: env_var("DASHBOARD_ADDR").unwrap_or_else(|| "127.0.0.1:7788".into()),
            dashboard_dist: env_path("DASHBOARD_DIST"),
            legacy_store,
            evidence_db,
            evolution_root,
            llm_url: env_var("LLM_URL")
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_string(),
            llm_model: env_var("LLM_MODEL").unwrap_or_default(),
            llm_key: non_empty("LLM_KEY").unwrap_or_default(),
            llm_protocol: LlmProtocol::from_env(),
            // No default endpoint: the address belongs to whoever runs this.
            cloud_url: non_empty("CLOUD_URL")
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_string(),
            cloud_api_key: non_empty("CLOUD_API_KEY").unwrap_or_default(),
            cloud_agent_name: non_empty("CLOUD_AGENT_NAME")
                .unwrap_or_else(|| DEFAULT_CLOUD_AGENT_NAME.into()),
            cloud_mode: CloudMode::from_env(),
            cloud_telemetry: telemetry_from_env(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Distinct names per test: the process environment is shared.
    #[test]
    fn env_var_prefers_the_new_name() {
        // SAFETY: this test owns both variables for the whole test.
        unsafe {
            std::env::set_var("SKILLROUTER_UNIT_PRIORITY", "old");
            std::env::set_var("RUSTSPACE_UNIT_PRIORITY", "new");
        }
        assert_eq!(env_var("UNIT_PRIORITY").as_deref(), Some("new"));
        unsafe {
            std::env::remove_var("SKILLROUTER_UNIT_PRIORITY");
            std::env::remove_var("RUSTSPACE_UNIT_PRIORITY");
        }
    }

    #[test]
    fn env_var_reads_the_legacy_name() {
        // SAFETY: this test owns the variable.
        unsafe { std::env::set_var("SKILLROUTER_UNIT_LEGACY", "/tmp/legacy") };
        assert_eq!(env_var("UNIT_LEGACY").as_deref(), Some("/tmp/legacy"));
        assert!(env_path("UNIT_LEGACY").is_some());
        unsafe { std::env::remove_var("SKILLROUTER_UNIT_LEGACY") };
    }

    #[test]
    fn env_var_unset_is_none_so_the_default_holds() {
        assert_eq!(env_var("UNIT_ABSENT"), None);
        assert_eq!(env_path("UNIT_ABSENT"), None);
        assert_eq!(non_empty("UNIT_ABSENT"), None);
    }

    #[test]
    fn blank_value_is_a_default_and_not_a_path() {
        // SAFETY: this test owns the variable.
        unsafe { std::env::set_var("RUSTSPACE_UNIT_BLANK", "   ") };
        assert_eq!(env_var("UNIT_BLANK").as_deref(), Some("   "));
        assert_eq!(env_path("UNIT_BLANK"), None);
        assert_eq!(non_empty("UNIT_BLANK"), None);
        unsafe { std::env::remove_var("RUSTSPACE_UNIT_BLANK") };
    }

    /// Distinct names per test: the process environment is shared, and these
    /// tests write `XDG_DATA_HOME` and the path variables.
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    const PATH_VARS: [&str; 8] = [
        "RUSTSPACE_DB",
        "SKILLROUTER_DB",
        "RUSTSPACE_LEGACY_STORE",
        "SKILLROUTER_LEGACY_STORE",
        "RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH",
        "SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH",
        "RUSTSPACE_EVOLUTION_STORAGE_ROOT",
        "SKILLROUTER_EVOLUTION_STORAGE_ROOT",
    ];

    /// Runs `f` with `XDG_DATA_HOME` on a fresh directory and every path
    /// variable cleared, then drops the directory and restores the environment.
    fn under_data_home<T>(tag: &str, f: impl FnOnce(&std::path::Path) -> T) -> T {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("rustspace-xdg-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: `ENV_LOCK` makes this test the only writer of these names.
        unsafe {
            for name in PATH_VARS {
                std::env::remove_var(name);
            }
            std::env::set_var("XDG_DATA_HOME", &dir);
        }
        let out = f(&dir);
        // SAFETY: as above.
        unsafe {
            std::env::remove_var("XDG_DATA_HOME");
            for name in PATH_VARS {
                std::env::remove_var(name);
            }
        }
        std::fs::remove_dir_all(&dir).ok();
        out
    }

    #[test]
    fn default_paths_live_under_the_rustspace_data_directory() {
        under_data_home("default", |dir| {
            let cfg = Config::from_env();
            assert_eq!(cfg.index_db, dir.join("rustspace/index.db"));
            assert_eq!(cfg.legacy_store, Some(dir.join("rustspace/skillrouter.db")));
            assert_eq!(cfg.evidence_db, dir.join("rustspace/evidence.db"));
            assert_eq!(cfg.evolution_root, dir.join("rustspace/evolution"));
        });
    }

    #[test]
    fn an_install_with_only_the_old_directory_keeps_using_it() {
        under_data_home("old-only", |dir| {
            std::fs::create_dir_all(dir.join("skillrouter")).unwrap();
            let cfg = Config::from_env();
            assert_eq!(cfg.index_db, dir.join("skillrouter/index.db"));
            assert_eq!(
                cfg.legacy_store,
                Some(dir.join("skillrouter/skillrouter.db"))
            );
            assert_eq!(cfg.evidence_db, dir.join("skillrouter/evidence.db"));
            assert_eq!(cfg.evolution_root, dir.join("skillrouter/evolution"));
        });
    }

    #[test]
    fn the_new_directory_wins_once_it_exists() {
        under_data_home("both", |dir| {
            std::fs::create_dir_all(dir.join("skillrouter")).unwrap();
            std::fs::create_dir_all(dir.join("rustspace")).unwrap();
            let cfg = Config::from_env();
            assert_eq!(cfg.index_db, dir.join("rustspace/index.db"));
            assert_eq!(cfg.legacy_store, Some(dir.join("rustspace/skillrouter.db")));
        });
    }

    #[test]
    fn an_explicit_path_still_beats_the_old_directory() {
        under_data_home("explicit", |dir| {
            std::fs::create_dir_all(dir.join("skillrouter")).unwrap();
            let explicit = dir.join("elsewhere/index.db");
            // SAFETY: `ENV_LOCK` makes this test the only writer of this name.
            unsafe { std::env::set_var("RUSTSPACE_DB", &explicit) };
            let cfg = Config::from_env();
            assert_eq!(cfg.index_db, explicit);
            assert_eq!(
                cfg.legacy_store,
                Some(dir.join("skillrouter/skillrouter.db"))
            );
        });
    }

    #[test]
    fn reusing_the_old_directory_warns_once() {
        under_data_home("warned", |dir| {
            std::fs::create_dir_all(dir.join("skillrouter")).unwrap();
            let _ = Config::from_env();
            let _ = Config::from_env();
            let warned = WARNED_LEGACY
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(warned.iter().filter(|name| **name == "DATA_DIR").count(), 1);
        });
    }

    #[test]
    fn legacy_warning_is_one_per_name() {
        // SAFETY: this test owns the variable.
        unsafe { std::env::set_var("SKILLROUTER_UNIT_WARN", "1") };
        for _ in 0..5 {
            assert_eq!(env_var("UNIT_WARN").as_deref(), Some("1"));
        }
        let warned = WARNED_LEGACY.lock().unwrap();
        assert_eq!(
            warned.iter().filter(|name| **name == "UNIT_WARN").count(),
            1
        );
        drop(warned);
        unsafe { std::env::remove_var("SKILLROUTER_UNIT_WARN") };
    }

    #[test]
    fn cloud_mode_defaults_to_off_and_accepts_live() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `ENV_LOCK` makes this test the only writer of these names.
        unsafe {
            std::env::remove_var("SKILLROUTER_CLOUD_MODE");
            std::env::remove_var("RUSTSPACE_CLOUD_MODE");
            std::env::remove_var("SKILLROUTER_CLOUD_URL");
            std::env::remove_var("RUSTSPACE_CLOUD_URL");
        }
        let cfg = Config::from_env();
        assert_eq!(cfg.cloud_mode, CloudMode::Off);
        assert_eq!(cfg.cloud_url, "", "no endpoint is assumed");
        // The address is the operator's, so a set value is taken as is.
        // SAFETY: as above.
        unsafe { std::env::set_var("RUSTSPACE_CLOUD_URL", "http://127.0.0.1:9000/") };
        assert_eq!(Config::from_env().cloud_url, "http://127.0.0.1:9000");
        // SAFETY: as above.
        unsafe { std::env::remove_var("RUSTSPACE_CLOUD_URL") };
        assert_eq!(cfg.cloud_agent_name, DEFAULT_CLOUD_AGENT_NAME);
        assert_eq!(cfg.cloud_api_key, "");
        // SAFETY: as above.
        unsafe { std::env::set_var("RUSTSPACE_CLOUD_MODE", " LIVE ") };
        assert_eq!(Config::from_env().cloud_mode, CloudMode::Live);
        // SAFETY: as above.
        unsafe { std::env::remove_var("RUSTSPACE_CLOUD_MODE") };
        // SAFETY: as above.
        unsafe { std::env::set_var("SKILLROUTER_CLOUD_MODE", "live") };
        assert_eq!(Config::from_env().cloud_mode, CloudMode::Live);
        // SAFETY: as above.
        unsafe { std::env::remove_var("SKILLROUTER_CLOUD_MODE") };
    }

    #[test]
    fn junk_cloud_mode_stays_off_with_one_warning() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `ENV_LOCK` makes this test the only writer of this name.
        unsafe { std::env::set_var("RUSTSPACE_CLOUD_MODE", "on") };
        assert_eq!(Config::from_env().cloud_mode, CloudMode::Off);
        assert_eq!(Config::from_env().cloud_mode, CloudMode::Off);
        let warned = WARNED_LEGACY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            warned
                .iter()
                .filter(|name| **name == "CLOUD_MODE_VALUE")
                .count(),
            1
        );
        drop(warned);
        // SAFETY: as above.
        unsafe { std::env::remove_var("RUSTSPACE_CLOUD_MODE") };
    }

    #[test]
    fn llm_protocol_reads_both_names_and_defaults_to_openai() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `ENV_LOCK` makes this test the only writer of these names.
        unsafe {
            std::env::remove_var("SKILLROUTER_LLM_PROTOCOL");
            std::env::remove_var("RUSTSPACE_LLM_PROTOCOL");
        }
        assert_eq!(Config::from_env().llm_protocol, LlmProtocol::Openai);
        // An empty value is the default, not a mistake.
        // SAFETY: as above.
        unsafe { std::env::set_var("RUSTSPACE_LLM_PROTOCOL", "  ") };
        assert_eq!(Config::from_env().llm_protocol, LlmProtocol::Openai);
        // SAFETY: as above.
        unsafe { std::env::set_var("RUSTSPACE_LLM_PROTOCOL", " Anthropic ") };
        assert_eq!(Config::from_env().llm_protocol, LlmProtocol::Anthropic);
        // SAFETY: as above.
        unsafe { std::env::remove_var("RUSTSPACE_LLM_PROTOCOL") };
        // SAFETY: as above.
        unsafe { std::env::set_var("SKILLROUTER_LLM_PROTOCOL", "anthropic") };
        assert_eq!(Config::from_env().llm_protocol, LlmProtocol::Anthropic);
        // SAFETY: as above.
        unsafe { std::env::remove_var("SKILLROUTER_LLM_PROTOCOL") };
    }

    #[test]
    fn junk_llm_protocol_stays_openai_with_one_warning() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `ENV_LOCK` makes this test the only writer of this name.
        unsafe {
            std::env::remove_var("SKILLROUTER_LLM_PROTOCOL");
            std::env::set_var("RUSTSPACE_LLM_PROTOCOL", "grpc");
        }
        assert_eq!(Config::from_env().llm_protocol, LlmProtocol::Openai);
        assert_eq!(Config::from_env().llm_protocol, LlmProtocol::Openai);
        let warned = WARNED_LEGACY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            warned
                .iter()
                .filter(|name| **name == "LLM_PROTOCOL_VALUE")
                .count(),
            1
        );
        drop(warned);
        // SAFETY: as above.
        unsafe { std::env::remove_var("RUSTSPACE_LLM_PROTOCOL") };
    }
}
