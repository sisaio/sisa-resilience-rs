# ADR-0004: Classify results through a trait

- Status: **Proposed**
- Date: 2026-11-27
- Deciders: Sang Au

## Context

Retry, the circuit breaker and hedging act on what a result means, not only on `Err`: an HTTP 503
returned as `Ok` is worth retrying, and an HTTP 400 is not. A dependency may also say how long to
wait, as `Retry-After` does.

## Decision

`Classify<T, E>` maps `&Result<T, E>` to an `Outcome`: `Success`, `Transient { retry_after }` or
`Permanent`. Any `Fn(&Result<T, E>) -> Outcome` is a `Classify`, and the classifier crate adds
ready-made ones for HTTP, sqlx and Redis. A pipeline takes its classifier when it is built, and
every strategy reads the same outcome.

## Consequences

- One rule per dependency, shared by every strategy, and `Retry-After` needs no API of its own.
- A pipeline's type names its classifier; a closure's type can't be written, so code that stores
  a pipeline uses a named function or a classifier type.

## Alternatives considered

- Act on `Err` only: misses failures returned as `Ok`.
- A classifier per strategy: rules that disagree, and more settings.
