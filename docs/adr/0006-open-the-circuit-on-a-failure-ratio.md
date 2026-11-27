# ADR-0006: Open the circuit on a failure ratio over a rolling window

- Status: **Proposed**
- Date: 2026-11-27
- Deciders: Sang Au

## Context

A circuit breaker stops calling a dependency while it fails, so callers fail fast and the
dependency gets room to recover. It has to decide when to open, what counts as a failure, what to
do with the attempt it rejects, and how to close again. Each choice shows in settings and metrics,
so changing it later breaks config files and dashboards.

## Decision

1. The breaker counts the attempts of the last `window_ms` in 10 buckets, so memory is fixed and
   an attempt leaves the window within a tenth of `window_ms` of its age reaching it.
2. It opens when the window holds at least `min_attempts` attempts and at least `failure_ratio` of
   them failed.
3. An attempt fails, for the breaker, when its classifier calls it `Transient` or it runs past the
   attempt timeout. `Success` and `Permanent` say the dependency answered, and count as healthy.
4. An open circuit rejects attempts with `ResilienceError::CircuitOpen` for `break_ms`, without
   running the operation. The call ends with the rejection: retry doesn't retry it.
5. After the break, one attempt runs as a probe and the others are rejected. Its success closes
   the circuit with an empty window; its failure opens it again for `break_ms`. A probe dropped
   before it ends, such as by the total timeout, frees its slot for the next attempt.
6. The breaker is off by default, and shared by a pipeline's clones, as
   [ADR-0003](0003-share-a-pipeline-by-cloning.md) says.

## Consequences

- One success in a burst of failures doesn't keep the circuit closed, and a quiet pipeline isn't
  opened by its first few failures.
- A rejected call returns at once, and spends no retry budget.
- A call whose first attempt opens the circuit returns `CircuitOpen`, not that attempt's error.
- A `Permanent` failure never opens the circuit: a dependency that answers every call with an
  error the classifier calls permanent stays called.

## Alternatives considered

- Opening after N consecutive failures: simpler, but a single success resets it, so a dependency
  failing nine calls in ten never trips it.
- A sliding log of every attempt: exact, but memory grows with the call rate.
- Retrying a `CircuitOpen`: the circuit stays open for the whole break, far longer than a backoff,
  so the retry only spends budget and time.
- Letting several probes through: a dependency recovering slowly gets a burst instead of a test.
