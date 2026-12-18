//! `rustspace` as a library: the modules behind the `rustspace` binary.
//!
//! The binary is a thin CLI over this crate. Integration tests reach the engine
//! modules (`store`, `trajectory`, later `analysis`/`evolution`) here instead of
//! shelling out to a scratch server.

pub mod analysis;
pub mod config;
pub mod dashboard;
pub mod evolution;
pub mod evolution_authoring;
pub mod evolution_triage;
pub mod index;
pub mod llm;
pub mod mcp;
pub mod metrics;
pub mod model;
pub mod recording;
pub mod schema;
pub mod search;
pub mod skills;
pub mod store;
pub mod trajectory;
pub mod trust;
pub mod trust_check;
