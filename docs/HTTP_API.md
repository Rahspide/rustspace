English | [简体中文](../zh/HTTP_API.md) | [Русский](../ru/HTTP_API.md)

# HTTP API

All API paths are under `/api/v1`. Except candidate rejection (`POST`), routes use `GET`. JSON response shapes are represented by `dashboard/src/api/types.ts`; individual database records may contain optional fields. Query parameters are read in `src/dashboard.rs` handlers.

| Method | Path | Purpose and response |
|---|---|---|
| GET | `/health` | Health JSON: `status`, `db_path`, `evidence_db_path`, `workflow_count`, `frontend_dist_exists`. |
| GET | `/search?q=...&limit=...` | Search results (`results`, `count`) with `skill_id`, `name`, `description`, `score`, and `category`; limit defaults to 20 and is bounded by the search maximum. |
| GET | `/overview` | `OverviewResponse`: health, pipeline, skills summary/top/recent, workflow summary. |
| GET | `/skills?active_only=&limit=&sort=&query=` | `{items, count, active_only}`; defaults active_only=true, limit=100, sort=score; sort accepts `score`, `updated`, or `name`; query matches skill text/tags. |
| GET | `/skills/stats` | `SkillStats`. |
| GET | `/skills/{skill_id}` | `SkillDetail`, including source and recent analyses. |
| GET | `/skills/{skill_id}/lineage` | `SkillLineage` nodes and edges. |
| GET | `/skills/{skill_id}/source` | `SkillSource` with existence, path, and optional content. |
| GET | `/evolution/jobs` | Evolution job collection (`EvolutionJob`). |
| GET | `/evolution/jobs/{job_id}` | Job detail (`EvolutionJob`). |
| GET | `/evolution/packets/{packet_id}` | Evidence packet record. |
| GET | `/evolution/decisions/{decision_id}` | Decision record. |
| GET | `/evolution/candidates` | Candidate collection (`EvolutionCandidate`). |
| GET | `/evolution/candidates/{candidate_id}` | Candidate detail (`EvolutionCandidate`). |
| POST | `/evolution/candidates/{candidate_id}/reject` | Optional JSON `reason` string (default `manual reject`); returns the updated candidate. |
| GET | `/evolution/review-items` | Review queue (`EvolutionReviewItem[]`). |
| GET | `/evolution/actions/{action_id}` | Action detail (`EvolutionAction`). |
| GET | `/quality-signals` | Quality signal audit rows (`QualitySignalAuditRow[]`). |
| GET | `/quality-signals/jobs` | Quality signal job records. |
| GET | `/evidence/refs/{ref_id}` | Evidence reference (`EvidenceRef`). |
| GET | `/evidence/refs/{ref_id}/preview` | Preview (`EvidenceRefPreview`); only permitted paths can be read. |
| GET | `/workflows` | Workflow summaries (`WorkflowSummary[]`). |
| GET | `/workflows/{workflow_id}` | Workflow detail (`WorkflowDetail`). |
| GET | `/workflows/{workflow_id}/artifacts/{artifact_path}` | Serves a workflow artifact, subject to root/path checks. |

`/search` serves the standalone HTML page. Unknown `/api/v1/*` paths return an API not-found response. Authentication behavior is described in [Dashboard](DASHBOARD.md).

The shared frontend interfaces define full shapes: `Skill`, `SkillStats`, `SkillLineage`, `EvolutionJob`, `EvolutionCandidate`, `EvolutionReviewItem`, `QualitySignalAuditRow`, `EvolutionAction`, `EvidenceRef`, `EvidenceRefPreview`, `WorkflowSummary`, and `WorkflowDetail`. Consult `dashboard/src/api/types.ts` for optional properties and nested object fields; handler-specific query parameters are in `src/dashboard.rs`.
