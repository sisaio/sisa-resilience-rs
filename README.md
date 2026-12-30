# sisa-resilience-rs

[![CI](https://github.com/sisaio/sisa-resilience-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sisaio/sisa-resilience-rs/actions/workflows/ci.yml)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/sisaio/sisa-resilience-rs/badge)](https://scorecard.dev/viewer/?uri=github.com/sisaio/sisa-resilience-rs)
[![codecov](https://codecov.io/gh/sisaio/sisa-resilience-rs/graph/badge.svg)](https://codecov.io/gh/sisaio/sisa-resilience-rs)
[![crates.io](https://img.shields.io/crates/v/sisa-resilience.svg)](https://crates.io/crates/sisa-resilience)
[![docs.rs](https://img.shields.io/docsrs/sisa-resilience)](https://docs.rs/sisa-resilience)
[![MSRV](https://img.shields.io/crates/msrv/sisa-resilience)](https://github.com/sisaio/sisa-resilience-rs/blob/main/Cargo.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/sisaio/sisa-resilience-rs/blob/main/LICENSE)

<!-- own: readme -->
Resilience for Rust services: every call to a dependency runs through one pipeline of strategies,
built once per dependency and shared by cloning.

```rust
use sisa_resilience::{Outcome, Pipeline, PipelineSettings};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // What a result means: an HTTP 5xx or a transport error may pass, anything else won't.
    let classify = |result: &Result<u16, std::io::Error>| match result {
        Ok(500..) | Err(_) => Outcome::transient(None),
        Ok(_) => Outcome::Success,
    };

    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = Some(10_000);
    settings.attempt_timeout_ms = Some(3_000);

    let payments = Pipeline::new("payments-api", classify)?.with_settings(settings)?;
    // Simulate a dependency that recovers on the second attempt.
    let status = payments
        .execute(async |attempt| Ok(if attempt.number() == 1 { 503 } else { 200 }))
        .await?;
    assert_eq!(status, 200);
    Ok(())
}
```

## Quick start

For the example above, add these dependencies to a Rust 2024 project and run `cargo run`.

```toml
[dependencies]
sisa-resilience = "0.2"
tokio = { version = "1", features = ["macros", "rt", "time"] }
```

- To wrap a Tower service, use `sisa-resilience = { version = "0.2", features = ["tower"] }`.
- Pipelines record metrics through `opentelemetry` 0.33. If your service sets up OpenTelemetry
  itself, use the same 0.33 release, or the pipelines record into a provider nobody installed;
  [observability](docs/observability.md) says why.
- The minimum supported Rust is 1.89.

## What it does

| Strategy | Setting | Default |
| --- | --- | --- |
| Total timeout: the whole call, every attempt included | `total_timeout_ms` | 30 s |
| Retry: jittered exponential backoff within a retry budget | `retry` | 3 attempts |
| Circuit breaker: fail fast while a dependency keeps failing | `circuit_breaker` | Off |
| Attempt timeout: one attempt | `attempt_timeout_ms` | 8 s |
| Bulkhead: cap attempts in flight | `bulkhead` | Off |

The strategies run in a fixed order, outermost first, whatever order the settings list them in;
[Architecture](docs/architecture.md#strategy-order) shows it. Hedging and fallback follow, as the
[roadmap](ROADMAP.md) says.

Settings are a plain struct with serde, so a pipeline reads its settings from a config file under
its name. Durations are milliseconds in fields that end in `_ms`, and `validate` names the field
that is out of range.

## Crates

Everything comes from one crate, `sisa-resilience`. Each part is also its own crate:
[core](https://github.com/sisaio/sisa-resilience-rs/tree/main/crates/core) holds the pipeline, its
settings and the strategies, and
[tower](https://github.com/sisaio/sisa-resilience-rs/tree/main/crates/tower), behind the facade's
`tower` feature, runs a tower service's requests through a pipeline.

## Examples

[examples/quickstart](examples/quickstart) calls a flaky dependency through a pipeline and shows
each strategy at work, then does the same through the tower layer:

```sh
cargo run -p quickstart --bin pipeline
cargo run -p quickstart --bin tower
```
<!-- end own -->

## More

- [Docs](https://github.com/sisaio/sisa-resilience-rs/blob/main/docs/README.md): how the crates fit and what
  they guarantee, each crate's spec, and the decisions.
- [Roadmap](https://github.com/sisaio/sisa-resilience-rs/blob/main/ROADMAP.md) and
  [changelog](https://github.com/sisaio/sisa-resilience-rs/blob/main/CHANGELOG.md).
- [Contributing](https://github.com/sisaio/sisa-resilience-rs/blob/main/CONTRIBUTING.md): building, testing
  and conventions.
- [Security](https://github.com/sisaio/sisa-resilience-rs/blob/main/SECURITY.md): reporting a vulnerability.

MIT licensed.
