# ADR-0003: Share a pipeline by cloning

- Status: **Proposed**
- Date: 2026-11-27
- Deciders: Sang Au

## Context

Every call to one dependency must share one circuit breaker and one retry budget. Polly does this
with a registry of named pipelines. sisa-caching-rs shares a store by cloning it: building it is
all the setup, with no hidden global state.

## Decision

A `Pipeline` is `Clone`; clones share the pipeline's state through an `Arc`. A service builds one
per dependency at startup and hands out clones. There is no registry.

## Consequences

- No global state, and nothing to look up by name at call time.
- A service must pass clones to where calls are made, as it passes a client or a store.
- Building a second pipeline under the same name gives a second, separate state.

## Alternatives considered

- A process-wide registry keyed by name: global state, and a second way to get a pipeline. On the
  roadmap's Later list, for a user who needs it.
