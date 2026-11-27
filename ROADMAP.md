# Roadmap

What shipped is in the [changelog](CHANGELOG.md). The issues and their milestones show the work in
progress. Each milestone is a release, and the milestones on GitHub come from
[.github/milestones.yml](.github/milestones.yml).

| Milestone | Status | Goal |
| --- | --- | --- |
| 0.1.0 | Next | First release: retry with jittered backoff and a budget, total and attempt timeouts, result classification, the closure API and metrics |
| 0.2.0 | Planned | Circuit breaker and bulkhead, and the tower adapter crate |
| 0.3.0 | Planned | Classifiers for HTTP, sqlx and Redis, and the standard presets |
| 0.4.0 | Planned | Hedging, fallback and the chaos strategy |

## Later

Ideas that wait until users ask for them:

- A registry of named pipelines, for services that can't pass clones around
  ([ADR-0003](docs/adr/0003-share-a-pipeline-by-cloning.md) says why there is none yet).
- Reloading a pipeline's settings without a restart.
- Load shedding and adaptive concurrency limits on the server side.
- Outbound rate limiting toward a partner's published limit.
- Detecting a bulkhead used again from inside its own call.
- Passing the remaining deadline downstream in headers by itself.
