# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.1](https://github.com/sisaio/sisa-resilience-rs/releases/tag/v0.2.1) - 2026-12-28

This patch republishes all three crates from the corrected Git history. The public API and
runtime behavior are unchanged from 0.2.0.

## [0.2.0](https://github.com/sisaio/sisa-resilience-rs/releases/tag/v0.2.0) - 2026-12-28

First release. Add `sisa-resilience = "0.2"` to your dependencies. Enable the `tower` feature
to wrap a Tower service. The minimum supported Rust version is 1.89.

### Added

- *(core)* `Pipeline`, built once per dependency with `new(name, classify)` and
  `with_settings(settings)`, shared by cloning, and run with `execute` over an async closure that
  gets the `Attempt` it runs as.
- *(core)* `PipelineSettings`, a serde struct that rejects unknown fields, with `validate` naming
  the field out of range. Strategies run in a fixed order: total timeout, retry, circuit breaker,
  attempt timeout, bulkhead.
- *(core)* Result classification through `Classify`, which any closure over the result
  implements, and `Outcome::Transient` carrying the wait a dependency asked for.
- *(core)* Total and attempt timeouts, 30 s and 8 s by default.
- *(core)* Retry with exponential backoff and full jitter, at least the wait the dependency asked
  for, capped by `max_attempts` and by a per-pipeline retry budget of 10% extra load.
- *(core)* A circuit breaker, off by default, that opens on a failure ratio over a rolling window
  and lets one probe through after its break; a rejected call returns `CircuitOpen`.
- *(core)* A bulkhead, off by default, that caps attempts in flight with a bounded queue; a
  rejected call returns `BulkheadFull`.
- *(core)* OpenTelemetry metrics under the meter `sisa-resilience` (retries, exhausted retries,
  timeouts, rejections, the breaker's state and call durations) and tracing spans per call and
  attempt.
- *(tower)* `PipelineLayer` and `PipelineService`, which run each request of a tower service
  through a pipeline, behind the facade's `tower` feature.
