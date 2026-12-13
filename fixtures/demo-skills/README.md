# Demo skill corpus

A sample corpus for SkillRouter. It exists so the indexer, search, dashboard and
rest of the demo have something realistic to show: 38 skills across 8 categories,
written as if they came from a working engineering team.

These are demo fixtures, not a curated library. They are not exhaustive, they are
not reviewed as production skills, and they cover only common workflows. Use them
to exercise the product, not as a recommendation for how to run yours.

## Layout

One directory per skill, one `SKILL.md` inside it:

```
demo-skills/
  SKILL.md            <- one skill per directory
  <skill-name>/
    SKILL.md
```

Each `SKILL.md` opens with YAML frontmatter and a short instruction body:

```markdown
---
name: flaky-test-triage
description: Isolate nondeterministic tests and decide whether to fix, quarantine or delete them.
---

# flaky-test-triage

Use when a test passes and fails on unchanged code.

## Triage
...
```

Both frontmatter fields are required: `name` is lowercase ASCII plus `-`, `_` or
`.`, at most 64 characters, and normally matches the directory name;
`description` is a single sentence. Unknown keys are ignored by the parser.

## Categories

| Category | Skills |
|---|---|
| Testing | `integration-test-fixtures`, `flaky-test-triage`, `property-based-testing`, `python-test-design` |
| Security | `authz-review`, `input-sanitization-review`, `dependency-audit-triage`, `secrets-rotation-runbook`, `tls-config-review` |
| Documentation | `readme-structure`, `changelog-curation`, `adr-writing`, `runbook-authoring`, `pdf-form-fill` |
| DevOps | `ci-pipeline-review`, `container-image-hardening`, `systemd-unit-review`, `log-retention-policy`, `backup-restore-drill` |
| Data | `sql-migration-review`, `schema-drift-audit`, `query-plan-review`, `etl-idempotency-review` |
| Frontend | `accessibility-audit`, `bundle-size-budget`, `css-regression-review`, `responsive-breakpoint-check` |
| API | `api-error-review`, `openapi-contract-review`, `pagination-design`, `rate-limit-design`, `idempotency-keys` |
| Refactoring | `extract-function-review`, `dead-code-sweep`, `dependency-upgrade-plan`, `naming-consistency-pass`, `module-boundary-review` |
| Workflow | `git-commit-hygiene` |

## Using it

Compose mounts this directory when `SKILLS_DIR` is unset:

```sh
docker compose up -d
# or point the mount at your own collection of skills
SKILLS_DIR=/path/to/your/skills docker compose up -d
```

Running the binary directly takes the same directory through the skill-root
setting (comma-separated for several roots):

```sh
SKILLROUTER_DIRS=./fixtures/demo-skills skillrouter index
```

The mount is read-only. Symlinks inside a skill root are not followed; a skill
reachable only through a link must be mounted at its real path.

## Adding a skill

Create a directory with a matching `SKILL.md`, keep the frontmatter fields, and
reindex. Names must stay unique, because the index keys one skill per name.

## Limits

No dependency between skills, no tool scripts, no assets. Real collections also
carry references, scripts and examples; this one deliberately keeps each skill
self-contained so the demo stays readable.
