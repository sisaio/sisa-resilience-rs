# sisa-resilience-rs

[![CI](https://github.com/sisaio/sisa-resilience-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sisaio/sisa-resilience-rs/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/sisaio/sisa-resilience-rs/graph/badge.svg)](https://codecov.io/gh/sisaio/sisa-resilience-rs)
[![MSRV](https://img.shields.io/badge/MSRV-1.89-blue)](https://github.com/sisaio/sisa-resilience-rs/blob/main/Cargo.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/sisaio/sisa-resilience-rs/blob/main/LICENSE)

Resilience for Rust services: every call to a dependency runs through one pipeline of strategies,
built once per dependency and shared by cloning.

```rust
use sisa_resilience::{Outcome, Pipeline, PipelineSettings};

// What a result means: an HTTP 5xx or a transport error may pass, anything else won't.
let classify = |result: &Result<u16, std::io::Error>| match result {
    Ok(500..) | Err(_) => Outcome::transient(None),
    Ok(_) => Outcome::Success,
};

let mut settings = PipelineSettings::default();
settings.total_timeout_ms = Some(10_000);

let payments = Pipeline::new("payments-api", classify)?.with_settings(settings)?;
let status = payments.execute(async |attempt| call(attempt).await).await?;
```

## Quick start

The crates aren't on crates.io yet: depend on the repository, pinned to a release tag.

```toml
[dependencies]
sisa-resilience = { git = "https://github.com/sisaio/sisa-resilience-rs", tag = "v0.2.0" }
# With the tower layer:
# sisa-resilience = { git = "https://github.com/sisaio/sisa-resilience-rs", tag = "v0.2.0", features = ["tower"] }
```

- The repository is private for now, so Cargo needs a git login that can read it: set
  `net.git-fetch-with-cli = true` under `[net]` in `.cargo/config.toml`, and Cargo fetches with
  your own `git`, through SSH or a credential helper such as `gh auth setup-git`. CI that builds
  your service needs a token that can read the repository too.
- Pipelines record metrics through `opentelemetry` 0.33. If your service sets up OpenTelemetry
  itself, use the same 0.33 release, or the pipelines record into a provider nobody installed;
  [observability](docs/observability.md) says why.
- The minimum supported Rust is 1.89.

## What it does

| Strategy | Setting | Default | Since |
| --- | --- | --- | --- |
| Total timeout: the whole call, every attempt included | `total_timeout_ms` | 30 s | 0.1.0 |
| Retry: jittered exponential backoff within a retry budget | `retry` | 3 attempts | 0.1.0 |
| Circuit breaker: fail fast while a dependency keeps failing | `circuit_breaker` | Off | 0.2.0 |
| Attempt timeout: one attempt | `attempt_timeout_ms` | 8 s | 0.1.0 |
| Bulkhead: cap attempts in flight | `bulkhead` | Off | 0.2.0 |

The strategies run in a fixed order, outermost first, whatever order the settings list them in;
[Architecture](docs/architecture.md#strategy-order) shows it. Hedging and fallback follow, as the [roadmap](ROADMAP.md) says.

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

## Docs

The [docs](docs/README.md) explain how the library works, [CONTRIBUTING.md](CONTRIBUTING.md) the
checks and the Git rules, and the [decisions](docs/adr/README.md) why it is this way.

## License

[MIT](LICENSE).
