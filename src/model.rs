//! Shared data types. The wire shapes mirror OpenSpace's MCP and dashboard
//! payloads: the hooks plugin and agent prompts depend on them.

use serde::{Deserialize, Serialize};

/// One search result, exactly the fields `search_skills` returns today:
/// `{"skill_id","name","description","source","score"}`, plus the trust
/// projection from the OpenSpace store (all `None`/`null` when the skill is
/// missing from `skill_records`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub score: f64,
    #[serde(default)]
    pub trust_state: Option<String>,
    #[serde(default)]
    pub trust_successes: Option<i64>,
    #[serde(default)]
    pub trust_failures: Option<i64>,
}

impl SearchHit {
    pub fn new(
        skill_id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
        score: f64,
    ) -> Self {
        Self {
            skill_id: skill_id.into(),
            name: name.into(),
            description: description.into(),
            source: "openspace-local".into(),
            score,
            trust_state: None,
            trust_successes: None,
            trust_failures: None,
        }
    }
}

/// `search_skills` response body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub results: Vec<SearchHit>,
    pub count: usize,
    pub source: String,
}

impl SearchResponse {
    pub fn new(results: Vec<SearchHit>) -> Self {
        let count = results.len();
        Self {
            results,
            count,
            source: "local".into(),
        }
    }
}
