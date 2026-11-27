# ADR-0002: One settings struct with a fixed order

- Status: **Proposed**
- Date: 2026-11-27
- Deciders: Sang Au

## Context

Polly builds a pipeline with a builder whose call order is the execution order. That makes the
order a user's choice, and the common mistake, an attempt timeout outside the retries, a silent
one. sisa-caching-rs builds every store with `new(name)?` and `with_settings(settings)?`, from a
`#[non_exhaustive]` serde struct with `u64` durations and one `validate`.

## Decision

A pipeline is `Pipeline::new(name, classify)?.with_settings(settings)?`. `PipelineSettings` is a
`#[non_exhaustive]` serde struct, built from `default()`, with every duration a `u64` in a field
ending `_ms` and every optional strategy an `Option`. `validate` names the field out of range.
The library fixes the strategy order, outermost first: total timeout, retry, circuit breaker,
attempt timeout, bulkhead; a setting can only turn a strategy off or tune it.

## Consequences

- Settings come straight from a config file, and a misspelled field fails.
- The order mistake can't be written, and one contract test per order covers every pipeline.
- A user who needs another order can't have it without a new ADR.

## Alternatives considered

- A builder whose call order sets the order: flexible, but it makes the common mistake easy and
  doesn't deserialize.
- A builder that sorts strategies into the fixed order: two ways to say one thing.
