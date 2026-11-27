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
| `Classify<T, E>` | What a result means; any `Fn(&Result<T, E>) -> Outcome` is one |
| `Outcome` | `Success`, `Transient { retry_after }` or `Permanent` |
| `Attempt` | What the operation knows: its number, from 1, and the time the call has left |
| `ResilienceError<E>` | `Inner(E)`, or `Timeout { kind }` with `TimeoutKind::Total` or `Attempt` |
| `SettingsError` | A name or setting out of range, with the field and the reason |
| `metrics` | The metrics a pipeline records, listed in its module docs; its items are `#[doc(hidden)]` |
| `settings::MAX_DURATION_MS` | The longest any duration setting may be: 365 days |

`execute` takes an `FnMut(Attempt) -> Future`, such as an async closure that borrows what it
uses: `pipeline.execute(async |attempt| client.get(url).send().await)`.

## Behaviour

1. `execute` takes the deadline `total_timeout_ms` from now, when it is set.
2. It runs attempt 1 of the operation, with that deadline in its `Attempt`, under
   `attempt_timeout_ms` when it is set.
3. It classifies the attempt's result and records a debug event with the outcome.
4. It returns the result, its error as `ResilienceError::Inner`; or, when a timeout elapses first,
   drops the attempt, counts it in `sisa.resilience.timeouts`, and returns
   `ResilienceError::Timeout` naming the timeout.
5. It records the call's duration and how it ended in `sisa.resilience.call.duration`.

The call runs in an info span `pipeline execute`, and each attempt in a debug span
`pipeline attempt`; [observability.md](../observability.md) lists them with the metrics.

Defaults: `total_timeout_ms` 30 000, `attempt_timeout_ms` 8 000.

## Guarantees and limits

See [Guarantees and limits](../architecture.md#guarantees-and-limits). This crate adds none of its
own.

## Errors

| Type | Says |
| --- | --- |
| `ResilienceError<E>` | Returned by `execute`: the operation's own error, or the timeout that stopped it |
| `SettingsError` | Returned by `new` for an empty name, and by `with_settings` and `validate` for a setting out of range |

## Formats

None yet: the headers a pipeline reads, such as `Retry-After`, arrive with the classifiers.

## Open questions

- Should `Attempt` carry a stable operation key for idempotency headers? It needs randomness,
  which is a new dependency.
