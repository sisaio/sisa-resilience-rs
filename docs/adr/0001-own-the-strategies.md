# ADR-0001: Own the strategies

- Status: **Proposed**
- Date: 2026-11-27
- Deciders: Sang Au

## Context

The first design built sisa-resilience as a facade over tower-resilience (0.9.x on 2026-11-04,
Resilience4j-style layers for tower services) and backon (1.6, retry for any future), and held 1.0
until tower-resilience settled its API. sisa-caching-rs, whose conventions every sisaio repository
follows, writes its own memory bounds and eviction instead of using `moka`, and asks before any new
dependency in a library crate.

A wrapper inherits each 0.x release that breaks its dependency's API, and tower-resilience's
per-pattern error types would reach our `ResilienceError`. tower-resilience works on tower
services only, so closures over a database or Redis call would need a second path through backon.
Timeouts, retry with jitter and a budget, a circuit breaker and a bulkhead are each a few hundred
lines over `tokio::time` and `tokio::sync`.

## Decision

The strategies are our own code, in `sisa-resilience-core`, over `tokio`. No tower-resilience,
backon or other resilience crate is a dependency. `tower` appears only in an adapter crate that
turns a pipeline into a `Layer`, behind the facade's `tower` feature.

## Consequences

- One code path serves closures and tower services, and our release schedule is our own.
- We write and test the strategies, the breaker's state machine above all.
- 1.0 depends on our API alone.

## Alternatives considered

- Wrap tower-resilience and backon: their breaking releases and error types become ours.
- Wrap only backon for retry: retry is the smallest strategy, and two retry paths would differ.
