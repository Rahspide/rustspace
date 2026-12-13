# Evolution

## Intake and admission

A task result is persisted and analyzed; analyzer suggestions become trigger jobs, evidence packets, decisions and candidates when intake runs. Jobs use `analysis:task_finished:<session>:<task>` and checkpoints use `analysis_intake:<session>:<task>`; candidate merge keys consolidate equivalent pending work. Repeating intake does not duplicate a processed task in the same session scope.

- **FIX** targets an existing skill; direct admission requires a named target, skill-file evidence and lifecycle evidence. Missing required evidence can reject it.
- **DERIVED** proposes a variant of a parent. It normally waits for admission and divergence evidence; a named parent without source evidence is rejected.
- **CAPTURED** proposes a new skill. It needs a complete capture contract, procedure and independent validation evidence, explicit source validation at admission, and an approving semantic review before apply.

`evolution --dry-run` counts pending intake without writes; `evolution [--limit N]` performs intake only. `evolve --drain [--limit N]` performs intake and authors pending admitted candidates into staging. `evolve --admit <candidate_id>|all [--source-validated]` explicitly rechecks admission; the source-validation flag is an operator assertion, not a substitute for evidence. `evolve --apply <action_id>|all` is the only explicit apply command. **No evolution timer or evolution authoring call auto-applies.** Apply writes the skill file and the registry rows; it does not refresh the search index, so a new or rewritten skill becomes visible to `search_skills` only after the next `skillrouter index` (or the index timer). Run `skillrouter index` after a manual apply that must be searchable at once. Separately, the MCP `fix_skill` tool writes a validated rewrite directly after making a backup; it does not use this staging/apply policy.

## Validation and staging

The model makes one authoring turn with a recovery attempt for a missing or unreadable response. Deterministic validation checks frontmatter shape, required name and description, nonempty body, sanitization, no whole-file fence or detected secrets, and intent/evaluation contracts. FIX also preserves existing frontmatter keys and kinds and bounds content to 0.5–2 times its original size. Create paths check new identity, duplicates and required routing/evaluation contract fields. Targets must remain within configured skill roots.

FIX semantic review is opt-in and produces warnings rather than a hard gate. CAPTURED semantic review is mandatory: rejection blocks the candidate; unavailable review may leave staging but no applicable action, and apply requires recorded approval. Behavior evaluation is disabled by default; the built-in worker cannot approve.

Artifacts are under `<evolution_root>/staging/stage_<32hex>/`: FIX stages `SKILL.md` and `meta.json`; DERIVED and CAPTURED stage `files/` and `meta.json`. Evidence DB stores authoring, validation and action records.

Common `blocked_reason` values: `admission_candidate`, `admission_rejected`, `awaiting_divergence_evidence`, `captured_source_validation_not_admitted`, `awaiting_authoring`, `authoring_failed`, `validation_rejected`, `semantic_rejected`, and `staged`. Applied actions clear the block.

## Apply and rollback

FIX checks the current base SHA-256 and staged content hash, refuses stale or changed content, makes `SKILL.md.bak-pre-evolve-<timestamp>`, atomically writes, and bumps lineage. If the write or lineage step fails it attempts to restore the backup. Create paths refuse existing targets, verify staged content, copy through a sibling temporary directory and rename; DERIVED preserves its parent and gets the next generation, CAPTURED starts at generation zero. Review the staged artifact and recorded validation before applying. For rollback, stop writers, restore the backup and reconcile registry/evidence lineage deliberately; filesystem restoration alone does not revert database records.
