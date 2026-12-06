# SkillRouter

Rust MCP skill search service and dashboard. Documentation is forthcoming.

## Databases

The engine writes two SQLite stores: `skillrouter.db` (skills, trajectory
events, analyses) and `evidence.db` (evolution jobs, packets, decisions,
candidates, actions). A first run creates both, including their parent
directories: `serve` provisions them before it starts listening, `evolve` and
`evolution` provision them before their intake pass, and `skillrouter init`
creates them explicitly and prints the resolved paths. The DDL lives in
`schema/store.sql` and `schema/evidence.sql` and is the live OpenSpace schema
verbatim; every statement is `IF NOT EXISTS`, so an existing database is left
untouched — no rows are dropped, rewritten or migrated. Override the locations
with `SKILLROUTER_LEGACY_STORE` (store) and
`SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` (evidence).
