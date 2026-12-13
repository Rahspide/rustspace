---
name: ci-pipeline-review
description: Review a CI pipeline for reproducibility, speed and failure clarity.
---

# ci-pipeline-review

Use when a pipeline is slow, flaky, or nobody trusts a red build.

## Review order

1. Determine what a green build actually proves. If the pipeline does not run the
   tests a developer runs locally, the discrepancy is the first fix.
2. Check checkout depth and caching. A shallow clone that then needs full
   history fails on tags; a cache key that ignores the lockfile silently serves
   stale dependencies.
3. Pin tool versions. A pipeline that installs "latest" changes overnight
   without a commit.
4. Separate stages by cost and dependency: lint and unit tests first, integration
   and packaging after, deploy last and only from the main branch.
5. Confirm failures are attributable: logs name the failing test, artifact
   uploads run even on failure, and the exit code propagates.
6. Look for hidden shared state: parallel jobs writing the same cache key,
   database name or artifact path.

## Speed

- Measure per-stage duration before optimising. Report the three slowest stages
  with numbers.
- Parallelise independent test shards; keep the shard split deterministic so a
  rerun of one shard reproduces the failure.
- Cache dependencies and build outputs, not test results.
- Skip work by paths when a change cannot affect an artefact, and keep the rule
  conservative. A wrong skip is worse than a slow build.

## Safety

- No secrets in pipeline logs; mask them and verify the mask with a test echo.
- Deploy steps require an explicit environment and a branch guard.
- Untrusted pull request code must not receive write credentials or deploy
  tokens.

## Output

Report pipeline stages with durations, the reproducibility defects found, the
secrets handling verdict, and the changes applied.
