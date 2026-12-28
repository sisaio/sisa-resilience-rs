# Crate: sisa-resilience-core

Status: **Draft** | Accepted | Implemented in <version> · Published: yes · Label: `area:core` · Commit scope: `core`

## Purpose

The pipeline every call to a dependency goes through, its settings, the classification of
results, the errors, and the strategies themselves. It does not adapt pipelines to tower or ship
classifiers for particular clients; those are crates of their own.

## Public contract

| Item | For |
| --- | --- |
| `Pipeline<C>` | A named set of strategies, built with `new(name, classify)?` and `with_settings(settings)?`, cloned to share, run with `execute` |
| `PipelineSettings` | The settings, a `#[non_exhaustive]` serde struct with `validate` |
| `RetrySettings` | The `retry` table: `max_attempts`, `base_delay_ms`, `max_delay_ms`, `jitter`, `budget_ratio` |
| `CircuitBreakerSettings` | The `circuit_breaker` table: `failure_ratio`, `min_attempts`, `window_ms`, `break_ms` |
| `BulkheadSettings` | The `bulkhead` table: `max_concurrent`, `max_queued` |
| `Jitter` | How a retry's wait is spread: `Full` or `None`, `"full"` or `"none"` in config |
| `Classify<T, E>` | What a result means; any `Fn(&Result<T, E>) -> Outcome` is one |
| `Outcome` | `Success`, `Transient { retry_after }` or `Permanent` |
| `Attempt` | What the operation knows: its number, from 1, and the time the call has left |
| `ResilienceError<E>` | `Inner(E)`; `Timeout { kind }` with `TimeoutKind::Total` or `Attempt`; `CircuitOpen`; or `BulkheadFull` |
| `SettingsError` | A name or setting out of range, with the field and the reason |
| `metrics` | The metrics a pipeline records, listed in its module docs; its items are `#[doc(hidden)]` |
| `settings::MAX_DURATION_MS` | The longest any duration setting may be: 365 days |

`execute` takes an `FnMut(Attempt) -> Future`, such as an async closure that borrows what it
uses: `pipeline.execute(async |attempt| client.get(url).send().await)`.

## Behaviour

1. `execute` takes the deadline `total_timeout_ms` from now, when it is set, and, when `retry` is
   set, adds `budget_ratio` of a retry to the pipeline's retry budget.
2. When `circuit_breaker` is set, it asks the breaker to let the attempt through. An open circuit
   rejects it: the call returns `ResilienceError::CircuitOpen` without running the operation,
   counted in `sisa.resilience.rejections`.
3. It runs attempt 1 of the operation, with that deadline in its `Attempt`, under
   `attempt_timeout_ms` when it is set. When `bulkhead` is set, the attempt first takes a slot,
   waiting in the queue under the same timeout; with the queue full, the call returns
   `ResilienceError::BulkheadFull` without running the operation, counted in
   `sisa.resilience.rejections`, and the breaker doesn't count it.
4. It classifies the attempt's result and records a debug event with the outcome. An attempt
   timeout counts as transient. The breaker counts a transient outcome as a failure, and may
   open, as [Circuit breaker](../architecture.md#circuit-breaker) says. After a probe closes
   the circuit, results from the previous window no longer count.
5. On a transient outcome, it retries as [Retry](../architecture.md#retry) says: it waits the
   jittered backoff, or the outcome's `retry_after` when longer, and runs the next attempt, while
   `max_attempts`, the deadline and the budget allow. The pipeline reserves a retry and drops
   the previous result before waiting. Starting the operation spends the reservation and counts
   in `sisa.resilience.retries`. Cancellation or rejection before then refunds it. A stop with
   retries still wanted counts in `sisa.resilience.retries.exhausted`.
6. It returns the last attempt's result, its error as `ResilienceError::Inner`; or, when a timeout
   elapses first, drops the attempt, counts it in `sisa.resilience.timeouts`, and returns
   `ResilienceError::Timeout` naming the timeout. If both work and its timer are ready on the
   same poll, the timeout wins. The total timeout takes precedence over the attempt timeout.
7. It records the call's duration and how it ended in `sisa.resilience.call.duration`.

The call runs in an info span `pipeline execute`, and each attempt in a debug span
`pipeline attempt`; [observability.md](../observability.md) lists them with the metrics.

Defaults: `total_timeout_ms` 30 000, `attempt_timeout_ms` 8 000, and `retry` on with
`max_attempts` 3, `base_delay_ms` 100, `max_delay_ms` 5 000, `jitter` full and `budget_ratio`
0.1. `circuit_breaker` is off; turned on, it defaults to `failure_ratio` 0.5, `min_attempts` 10,
`window_ms` 30 000 and `break_ms` 30 000. `bulkhead` is off; turned on, it defaults to
`max_concurrent` 100 and `max_queued` 0.

## Guarantees and limits

See [Guarantees and limits](../architecture.md#guarantees-and-limits). This crate adds none of its
own. The retry budget saves at most 10 retries, and the breaker's window has 10 buckets, both
constants rather than settings.

## Errors

| Type | Says |
| --- | --- |
| `ResilienceError<E>` | Returned by `execute`: the operation's own error, the timeout that stopped it, or the open circuit or full bulkhead that rejected it |
| `SettingsError` | Returned by `new` for an empty name, and by `with_settings` and `validate` for a setting out of range |

## Formats

None yet: the headers a pipeline reads, such as `Retry-After`, arrive with the classifiers. A
classifier passes a parsed `Retry-After` as the `retry_after` of `Outcome::Transient`.

## Open questions

- Should `Attempt` carry a stable operation key for idempotency headers? It needs randomness,
  which is a new dependency.
