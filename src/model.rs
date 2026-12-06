//! Shared data types. The wire shapes mirror OpenSpace's MCP and dashboard
//! payloads: the hooks plugin and agent prompts depend on them.

use serde::{Deserialize, Serialize};

/// One skill as stored in the index.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDoc {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub path: String,
    /// local category from the legacy classification store, may be empty
    pub category: String,
    pub local_category_path: String,
    pub tags: Vec<String>,
    pub total_selections: i64,
    pub completion_rate: f64,
    pub effective_rate: f64,
    pub is_active: bool,
    pub enabled: bool,
    /// sha256 of the raw SKILL.md, used to skip re-embedding unchanged files
    pub content_hash: String,
}

/// One search result, exactly the fields `search_skills` returns today:
/// `{"skill_id","name","description","source","score"}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub score: f64,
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
